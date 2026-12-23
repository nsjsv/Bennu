/// sRGB 颜色，非预乘透明度，分量 0..=1。画布内部存预乘值，只在落到像素时换算一次。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const TRANSPARENT: Color = Color::rgba(0.0, 0.0, 0.0, 0.0);

    pub const fn rgba(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    /// `0xRRGGBB`，不透明。
    pub const fn hex(rgb: u32) -> Self {
        Self::rgba(
            ((rgb >> 16) & 0xff) as f32 / 255.0,
            ((rgb >> 8) & 0xff) as f32 / 255.0,
            (rgb & 0xff) as f32 / 255.0,
            1.0,
        )
    }

    /// 按 OKLCH 取色：`lightness` 0..=1，`chroma` 约 0..=0.37，`hue` 角度。这个空间里明度
    /// 是按人眼感受均匀的，同一明度的不同色相看起来一样亮，配色按明度分档才对得齐。
    /// 超出 sRGB 能显示的范围时保持明度和色相、降低彩度。
    pub fn oklch(lightness: f32, chroma: f32, hue: f32) -> Self {
        let in_gamut = |chroma: f32| {
            let linear = oklab_to_linear_srgb(lightness, chroma, hue);
            linear
                .iter()
                .all(|channel| (-1e-4..=1.0 + 1e-4).contains(channel))
        };
        let mut chroma = chroma.max(0.0);
        if !in_gamut(chroma) {
            let (mut low, mut high) = (0.0, chroma);
            for _ in 0..16 {
                let middle = (low + high) / 2.0;
                if in_gamut(middle) {
                    low = middle;
                } else {
                    high = middle;
                }
            }
            chroma = low;
        }
        let [r, g, b] = oklab_to_linear_srgb(lightness, chroma, hue).map(linear_to_srgb);
        Self::rgba(r, g, b, 1.0)
    }

    /// 反过来：这个颜色（不看透明度）在 OKLCH 里的明度、彩度、色相（角度，0..360）。拿别人给的颜色（配色方案）
    /// 按自己的明度分档时用。
    pub fn to_oklch(self) -> (f32, f32, f32) {
        let [r, g, b] = [self.r, self.g, self.b].map(srgb_to_linear);
        let l = (0.412_221_47 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
        let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
        let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
        let lightness = 0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s;
        let a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
        let b = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
        (
            lightness,
            a.hypot(b),
            b.atan2(a).to_degrees().rem_euclid(360.0),
        )
    }

    pub const fn with_alpha(self, a: f32) -> Self {
        Self::rgba(self.r, self.g, self.b, a)
    }

    /// 按 `t` 从 `self` 过渡到 `other`（0 = self，1 = other）。
    pub fn mix(self, other: Color, t: f32) -> Color {
        let t = t.clamp(0.0, 1.0);
        Color::rgba(
            self.r + (other.r - self.r) * t,
            self.g + (other.g - self.g) * t,
            self.b + (other.b - self.b) * t,
            self.a + (other.a - self.a) * t,
        )
    }

    /// 把 `overlay` 按它自己的透明度盖在不透明的 `self` 上，得到不透明色。
    pub fn over(self, overlay: Color) -> Color {
        self.mix(overlay.with_alpha(1.0), overlay.a)
    }

    /// 把 `self` 这一层叠在 `ground` 上得到的一个颜色，两样都可以半透明：盖在 `ground` 后面的东西上，和先盖
    /// `ground` 再盖 `self` 一样。
    pub fn laid_on(self, ground: Color) -> Color {
        let below = ground.a * (1.0 - self.a);
        let alpha = self.a + below;
        if alpha <= 0.0 {
            return Color::TRANSPARENT;
        }
        let channel = |layer: f32, ground: f32| (layer * self.a + ground * below) / alpha;
        Color::rgba(
            channel(self.r, ground.r),
            channel(self.g, ground.g),
            channel(self.b, ground.b),
            alpha,
        )
    }

    /// 淡到原来的 `opacity`（0..=1）：自己本来就半透明的接着往下淡。
    pub const fn faded(self, opacity: f32) -> Color {
        self.with_alpha(self.a * opacity)
    }

    /// 相对亮度（无障碍标准的算法，0 纯黑、1 纯白），不看透明度。
    pub fn luminance(self) -> f32 {
        0.2126 * srgb_to_linear(self.r)
            + 0.7152 * srgb_to_linear(self.g)
            + 0.0722 * srgb_to_linear(self.b)
    }

    /// 两种不透明颜色的对比度（1..=21）：相对亮度大的加 0.05 比小的加 0.05（无障碍标准的算法）。
    pub fn contrast(self, other: Color) -> f32 {
        let (one, other) = (self.luminance(), other.luminance());
        (one.max(other) + 0.05) / (one.min(other) + 0.05)
    }

    /// 预乘后的一个像素（字节顺序见 [`crate::Canvas`]），透明度再乘上 `coverage`（抗锯齿覆盖率）。
    pub(crate) fn premultiplied(self, coverage: f32) -> [u8; 4] {
        let alpha = (self.a * coverage).clamp(0.0, 1.0);
        let channel = |value: f32| (value.clamp(0.0, 1.0) * alpha * 255.0 + 0.5) as u8;
        [
            channel(self.b),
            channel(self.g),
            channel(self.r),
            (alpha * 255.0 + 0.5) as u8,
        ]
    }
}

fn oklab_to_linear_srgb(lightness: f32, chroma: f32, hue: f32) -> [f32; 3] {
    let (sin, cos) = hue.to_radians().sin_cos();
    let (a, b) = (chroma * cos, chroma * sin);
    let l = (lightness + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let m = (lightness - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let s = (lightness - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    [
        4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
        -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s,
        -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
    ]
}

fn srgb_to_linear(channel: f32) -> f32 {
    if channel <= 0.040_45 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(channel: f32) -> f32 {
    let channel = channel.clamp(0.0, 1.0);
    if channel <= 0.003_130_8 {
        channel * 12.92
    } else {
        1.055 * channel.powf(1.0 / 2.4) - 0.055
    }
}

#[cfg(test)]
mod tests {
    use super::Color;

    /// 按 OKLCH 取的颜色再量回去，明度、彩度、色相都对得上（配色方案的颜色靠它分档）。
    #[test]
    fn oklch_reads_back_what_it_made() {
        for (lightness, chroma, hue) in
            [(0.25, 0.03, 280.0), (0.72, 0.12, 30.0), (0.95, 0.01, 140.0)]
        {
            let (l, c, h) = Color::oklch(lightness, chroma, hue).to_oklch();
            assert!((l - lightness).abs() < 2e-3, "{l} {lightness}");
            assert!((c - chroma).abs() < 2e-3, "{c} {chroma}");
            assert!((h - hue).abs() < 1.0, "{h} {hue}");
        }
    }

    /// 几层半透明的先叠成一层再盖，和一层层盖上去一样。
    #[test]
    fn layers_laid_together_cover_like_laying_them_one_by_one() {
        let ground = Color::hex(0x336699).with_alpha(0.8);
        let layer = Color::hex(0xffcc00).with_alpha(0.3);
        for behind in [Color::hex(0x000000), Color::hex(0xffffff)] {
            let together = behind.over(layer.laid_on(ground));
            let one_by_one = behind.over(ground).over(layer);
            for (got, wanted) in [
                (together.r, one_by_one.r),
                (together.g, one_by_one.g),
                (together.b, one_by_one.b),
            ] {
                assert!((got - wanted).abs() < 1e-5, "{got} {wanted}");
            }
        }
    }

    #[test]
    fn contrast_matches_the_reference_values() {
        let (white, black) = (Color::hex(0xffffff), Color::hex(0x000000));
        assert!((white.contrast(black) - 21.0).abs() < 0.01);
        assert!((Color::hex(0x777777).contrast(white) - 4.48).abs() < 0.02);
    }

    #[test]
    fn oklch_greys_and_white_land_on_the_right_srgb_values() {
        let white = Color::oklch(1.0, 0.0, 0.0);
        assert!(
            (white.r - 1.0).abs() < 1e-3
                && (white.g - 1.0).abs() < 1e-3
                && (white.b - 1.0).abs() < 1e-3
        );
        let grey = Color::oklch(0.5, 0.0, 0.0);
        assert!((grey.r - grey.g).abs() < 1e-3 && (grey.g - grey.b).abs() < 1e-3);
    }

    #[test]
    fn out_of_gamut_chroma_is_reduced_not_clipped_per_channel() {
        let vivid = Color::oklch(0.6, 0.5, 260.0);
        for channel in [vivid.r, vivid.g, vivid.b] {
            assert!((0.0..=1.0).contains(&channel));
        }
        assert!(vivid.b > vivid.r, "色相还应是蓝的");
    }
}
