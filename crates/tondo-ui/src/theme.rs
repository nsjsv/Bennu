//! 主题：颜色角色、圆角档位、字号。控件只从这里取，不写死数字。
//!
//! 默认是 B 风格偏中性：层次靠几档明度，不靠线；灰几乎不带颜色，强调色是低彩度的灰蓝，
//! 只用在选中、焦点、主要操作上。颜色都在 OKLCH 里按明度分档算出来，深浅两套对得齐。

use std::sync::LazyLock;

use tondo::Color;

/// 强调色的色相（OKLCH 角度）。灰也带一点点这个色相，整套颜色才是一家人。
const ACCENT_HUE: f32 = 255.0;
const DANGER_HUE: f32 = 25.0;

/// 颜色角色。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Window,
    Card,
    Raised,
    High,
    Outline,
    Text,
    Muted,
    Faint,
    Accent,
    OnAccent,
    AccentSoft,
    OnAccentSoft,
    Danger,
    DangerSoft,
    Knob,
    Popover,
    Inverse,
    OnInverse,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub window: Color,
    pub card: Color,
    pub raised: Color,
    pub high: Color,
    pub outline: Color,
    pub text: Color,
    pub muted: Color,
    pub faint: Color,
    pub accent: Color,
    pub on_accent: Color,
    pub accent_soft: Color,
    pub on_accent_soft: Color,
    pub danger: Color,
    pub danger_soft: Color,
    /// 分段控件里选中的那块：比底下那层亮。
    pub knob: Color,
    /// 开关、滑块的圆钮：深浅两套都近白，底下垫一点影子，像一颗实在的钮。
    pub thumb: Color,
    /// 下拉菜单这种浮在上面的面板。
    pub popover: Color,
    pub shadow: Color,
    /// 对话框开着时盖住整个窗口的那层：背后看得出是什么，又明显退到后面。
    pub scrim: Color,
    /// 提示框、通知这种「反着来」的小块。
    pub inverse: Color,
    pub on_inverse: Color,
    /// 反色底上的强调色（通知里的「撤销」）。
    pub inverse_accent: Color,
    /// 自己画的窗口边框和窗口阴影。
    pub frame_border: Color,
    pub frame_shadow: Color,
    /// 彩色标签点的亮度和彩度，色相由标签自己定。
    pub tag: Tint,
    /// 带色相的小块（文件类型图标）的底和图案：各色相一样亮。
    pub tint_back: Tint,
    pub tint_fore: Tint,
}

/// 只定亮度和彩度的颜色，色相用的时候给。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tint {
    pub lightness: f32,
    pub chroma: f32,
}

impl Tint {
    pub fn hue(self, hue: f32) -> Color {
        Color::oklch(self.lightness, self.chroma, hue)
    }

    fn mix(self, other: Tint, t: f32) -> Tint {
        Tint {
            lightness: self.lightness + (other.lightness - self.lightness) * t,
            chroma: self.chroma + (other.chroma - self.chroma) * t,
        }
    }
}

impl Palette {
    /// 某个色相的标签色：各色相一样亮、一样淡，放在一起不抢。
    pub fn tag(&self, hue: f32) -> Color {
        self.tag.hue(hue)
    }

    /// 某个色相的小块的底色和图案色。
    pub fn tinted(&self, hue: f32) -> (Color, Color) {
        (self.tint_back.hue(hue), self.tint_fore.hue(hue))
    }

    pub fn tone(&self, tone: Tone) -> Color {
        match tone {
            Tone::Window => self.window,
            Tone::Card => self.card,
            Tone::Raised => self.raised,
            Tone::High => self.high,
            Tone::Outline => self.outline,
            Tone::Text => self.text,
            Tone::Muted => self.muted,
            Tone::Faint => self.faint,
            Tone::Accent => self.accent,
            Tone::OnAccent => self.on_accent,
            Tone::AccentSoft => self.accent_soft,
            Tone::OnAccentSoft => self.on_accent_soft,
            Tone::Danger => self.danger,
            Tone::DangerSoft => self.danger_soft,
            Tone::Knob => self.knob,
            Tone::Popover => self.popover,
            Tone::Inverse => self.inverse,
            Tone::OnInverse => self.on_inverse,
        }
    }

    /// 悬停、按下时盖在控件上的一层：正文色的淡色，深浅两套里都是「亮一点 / 暗一点」。
    pub fn state_layer(&self, amount: f32) -> Color {
        self.text.with_alpha(amount)
    }

    fn mix(&self, other: &Palette, t: f32) -> Palette {
        let mix = |a: Color, b: Color| a.mix(b, t);
        Palette {
            window: mix(self.window, other.window),
            card: mix(self.card, other.card),
            raised: mix(self.raised, other.raised),
            high: mix(self.high, other.high),
            outline: mix(self.outline, other.outline),
            text: mix(self.text, other.text),
            muted: mix(self.muted, other.muted),
            faint: mix(self.faint, other.faint),
            accent: mix(self.accent, other.accent),
            on_accent: mix(self.on_accent, other.on_accent),
            accent_soft: mix(self.accent_soft, other.accent_soft),
            on_accent_soft: mix(self.on_accent_soft, other.on_accent_soft),
            danger: mix(self.danger, other.danger),
            danger_soft: mix(self.danger_soft, other.danger_soft),
            knob: mix(self.knob, other.knob),
            thumb: mix(self.thumb, other.thumb),
            popover: mix(self.popover, other.popover),
            shadow: mix(self.shadow, other.shadow),
            scrim: mix(self.scrim, other.scrim),
            inverse: mix(self.inverse, other.inverse),
            on_inverse: mix(self.on_inverse, other.on_inverse),
            inverse_accent: mix(self.inverse_accent, other.inverse_accent),
            frame_border: mix(self.frame_border, other.frame_border),
            frame_shadow: mix(self.frame_shadow, other.frame_shadow),
            tag: self.tag.mix(other.tag, t),
            tint_back: self.tint_back.mix(other.tint_back, t),
            tint_fore: self.tint_fore.mix(other.tint_fore, t),
        }
    }
}

/// 圆角档位（逻辑像素）。嵌套的两层差一档，看着同心。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Radii {
    pub window: f32,
    pub card: f32,
    /// 卡片上的分组面板。
    pub panel: f32,
    /// 浮层：下拉菜单、通知。
    pub popover: f32,
    /// 按钮、输入框、分段、侧栏项。
    pub control: f32,
    /// 控件里面的一层（分段的滑块、菜单项）和小的图标按钮、标签。
    pub inner: f32,
    pub row: f32,
    pub tip: f32,
    pub checkbox: f32,
}

impl Default for Radii {
    fn default() -> Self {
        Self {
            window: 12.0,
            card: 16.0,
            panel: 14.0,
            popover: 12.0,
            control: 9.0,
            inner: 7.0,
            row: 8.0,
            tip: 6.0,
            checkbox: 5.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub palette: Palette,
    pub radius: Radii,
    /// 正文字号（逻辑像素）。
    pub body: f32,
    /// 说明文字。
    pub caption: f32,
    /// 按钮、输入框的高度。
    pub control_height: f32,
}

impl Default for Theme {
    fn default() -> Self {
        Theme::dark()
    }
}

impl Theme {
    pub fn dark() -> Self {
        Self::with_palette(*DARK)
    }

    pub fn light() -> Self {
        Self::with_palette(*LIGHT)
    }

    /// 深浅之间的过渡，`t` = 0 深色，1 浅色。
    pub fn between(t: f32) -> Self {
        Self::with_palette(DARK.mix(&LIGHT, t))
    }

    /// 从这套主题过渡到 `other` 走到 `t`：颜色渐变，尺寸直接用 `other` 的。
    pub fn mix(&self, other: &Theme, t: f32) -> Theme {
        Theme {
            palette: self.palette.mix(&other.palette, t),
            ..*other
        }
    }

    fn with_palette(palette: Palette) -> Self {
        Self {
            palette,
            radius: Radii::default(),
            body: 13.5,
            caption: 12.5,
            control_height: 36.0,
        }
    }
}

fn neutral(lightness: f32, chroma: f32) -> Color {
    Color::oklch(lightness, chroma, ACCENT_HUE)
}

fn danger(lightness: f32, chroma: f32) -> Color {
    Color::oklch(lightness, chroma, DANGER_HUE)
}

static DARK: LazyLock<Palette> = LazyLock::new(|| Palette {
    window: neutral(0.17, 0.004),
    card: neutral(0.212, 0.004),
    raised: neutral(0.25, 0.005),
    high: neutral(0.295, 0.005),
    outline: neutral(0.44, 0.006),
    text: neutral(0.93, 0.003),
    muted: neutral(0.70, 0.006),
    faint: neutral(0.50, 0.005),
    accent: neutral(0.72, 0.075),
    on_accent: neutral(0.20, 0.02),
    accent_soft: neutral(0.32, 0.032),
    on_accent_soft: neutral(0.94, 0.012),
    danger: danger(0.70, 0.11),
    danger_soft: danger(0.32, 0.045),
    knob: neutral(0.42, 0.005),
    thumb: neutral(0.97, 0.003),
    popover: neutral(0.28, 0.005),
    shadow: Color::rgba(0.0, 0.0, 0.0, 0.40),
    scrim: Color::rgba(0.0, 0.0, 0.0, 0.45),
    inverse: neutral(0.90, 0.004),
    on_inverse: neutral(0.22, 0.005),
    inverse_accent: neutral(0.48, 0.09),
    // 深色窗口的边是很淡的白线，阴影浓一些；浅色的边是很淡的黑线，阴影淡一些。
    frame_border: Color::rgba(1.0, 1.0, 1.0, 0.10),
    frame_shadow: Color::rgba(0.0, 0.0, 0.0, 0.55),
    tag: Tint {
        lightness: 0.72,
        chroma: 0.08,
    },
    tint_back: Tint {
        lightness: 0.30,
        chroma: 0.025,
    },
    tint_fore: Tint {
        lightness: 0.78,
        chroma: 0.065,
    },
});

static LIGHT: LazyLock<Palette> = LazyLock::new(|| Palette {
    window: neutral(0.958, 0.003),
    card: neutral(1.0, 0.0),
    raised: neutral(0.968, 0.003),
    high: neutral(0.93, 0.004),
    outline: neutral(0.80, 0.005),
    text: neutral(0.24, 0.005),
    muted: neutral(0.52, 0.008),
    faint: neutral(0.72, 0.005),
    accent: neutral(0.52, 0.09),
    on_accent: neutral(0.99, 0.005),
    accent_soft: neutral(0.925, 0.018),
    on_accent_soft: neutral(0.28, 0.04),
    danger: danger(0.56, 0.14),
    danger_soft: danger(0.94, 0.025),
    knob: neutral(1.0, 0.0),
    thumb: neutral(1.0, 0.0),
    popover: neutral(1.0, 0.0),
    shadow: Color::oklch(0.25, 0.01, ACCENT_HUE).with_alpha(0.10),
    scrim: Color::oklch(0.20, 0.01, ACCENT_HUE).with_alpha(0.28),
    inverse: neutral(0.28, 0.005),
    on_inverse: neutral(0.96, 0.002),
    inverse_accent: neutral(0.80, 0.06),
    frame_border: Color::rgba(0.0, 0.0, 0.0, 0.13),
    frame_shadow: Color::rgba(0.0, 0.0, 0.0, 0.28),
    tag: Tint {
        lightness: 0.60,
        chroma: 0.10,
    },
    tint_back: Tint {
        lightness: 0.94,
        chroma: 0.02,
    },
    tint_fore: Tint {
        lightness: 0.55,
        chroma: 0.075,
    },
});
