//! 主题：颜色角色、圆角档位、字号。控件只从这里取，不写死数字。
//!
//! 默认是一张连续的纸：窗口底（侧栏）和内容区只差一档明度，不靠线、不靠浮起的卡片分层；灰几乎不带颜色，
//! 略偏冷。界面本身只用黑白灰：选中是亮一档的灰，强调色是墨色（深色主题里近白、浅色里近黑），开着的开关、
//! 勾选、主按钮、焦点都用它。颜色留给内容（文件夹、文件类型、标签、照片）。
//! 颜色都在 OKLCH 里按明度分档算出来，深浅两套对得齐。

use std::sync::LazyLock;

use tondo::{Color, FontWeight, PointerShape};

use crate::highlight::TokenKind;

/// 灰带的那一点点色相（OKLCH 角度）：略偏冷的灰。
const ACCENT_HUE: f32 = 265.0;
const DANGER_HUE: f32 = 25.0;

/// 颜色角色。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Window,
    /// 窗口里放内容的那张纸，方的一整块，只垫在窗口底上：颜色是 [`Self::Card`]，窗口透明时它也透一点，比窗口底
    /// 实，字看得清。
    Sheet,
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
    /// 看片、看图时画面四周：深浅两套都是纯黑，不跟主题，画面边缘不被一圈灰抢走。
    Backstage,
    /// 压在后面东西上的那一层暗（[`Palette::scrim`]）：对话框背后，编辑工具栏时文件区、侧栏上面。
    Scrim,
    /// 代码里一种记号的颜色（[`Palette::syntax`]）；Markdown 的链接也用 [`TokenKind::Link`] 的。
    Syntax(TokenKind),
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
    /// 选中的字底下垫的那层：强调色半透明，垫在输入框、卡片、窗口哪种底上都看得出，字照样看得清。
    /// `accent_soft` 和输入框的底只差一点亮度，选中了像没选。
    pub selection: Color,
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
    /// 自己画的窗口边框和窗口阴影。
    pub frame_border: Color,
    pub frame_shadow: Color,
    /// 彩色标签点的亮度和彩度，色相由标签自己定。
    pub tag: Tint,
    /// 带色相的小块（文件类型图标）的底和图案：各色相一样亮。
    pub tint_back: Tint,
    pub tint_fore: Tint,
    /// 代码高亮的记号：各种记号一样亮、一样浓，只换色相（[`Palette::syntax`]）。
    pub code: Tint,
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

    /// 和标签色一样亮的灰（没有颜色的标签）。
    pub fn tag_gray(&self) -> Color {
        Color::oklch(self.tag.lightness, 0.0, 0.0)
    }

    /// 某个色相的小块的底色和图案色。
    pub fn tinted(&self, hue: f32) -> (Color, Color) {
        (self.tint_back.hue(hue), self.tint_fore.hue(hue))
    }

    /// 代码里一种记号的颜色。注释退到和次要的字一样的灰；别的按种类取色相，同一种颜色只给意思相近的几种
    /// （数字、转义、属性都是「字面的值」）。
    pub fn syntax(&self, kind: TokenKind) -> Color {
        let hue = match kind {
            TokenKind::Comment => return self.muted,
            TokenKind::Keyword => 310.0,
            TokenKind::String | TokenKind::Inserted => 145.0,
            TokenKind::Number | TokenKind::Escape | TokenKind::Attribute => 60.0,
            TokenKind::Constant | TokenKind::Heading => 240.0,
            TokenKind::Type => 195.0,
            TokenKind::Function | TokenKind::Link => 275.0,
            TokenKind::Tag | TokenKind::Invalid | TokenKind::Deleted => 25.0,
        };
        self.code.hue(hue)
    }

    pub fn tone(&self, tone: Tone) -> Color {
        match tone {
            Tone::Window => self.window,
            Tone::Sheet | Tone::Card => self.card,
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
            Tone::Backstage => Color::rgba(0.0, 0.0, 0.0, 1.0),
            Tone::Scrim => self.scrim,
            Tone::Syntax(kind) => self.syntax(kind),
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
            selection: mix(self.selection, other.selection),
            knob: mix(self.knob, other.knob),
            thumb: mix(self.thumb, other.thumb),
            popover: mix(self.popover, other.popover),
            shadow: mix(self.shadow, other.shadow),
            scrim: mix(self.scrim, other.scrim),
            inverse: mix(self.inverse, other.inverse),
            on_inverse: mix(self.on_inverse, other.on_inverse),
            frame_border: mix(self.frame_border, other.frame_border),
            frame_shadow: mix(self.frame_shadow, other.frame_shadow),
            tag: self.tag.mix(other.tag, t),
            tint_back: self.tint_back.mix(other.tint_back, t),
            tint_fore: self.tint_fore.mix(other.tint_fore, t),
            code: self.code.mix(other.code, t),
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

/// 圆角的档。容器、图片只按档取，不写死数字：用户把圆角收小、去掉时一起变（[`Radii::scaled`]）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Corner {
    /// 直角。
    #[default]
    Square,
    Window,
    Card,
    Panel,
    Popover,
    Control,
    Inner,
    Row,
    Tip,
    Checkbox,
    /// 短边的一半（圆点、胶囊）：是圆的就一直是圆的，不跟着收小。
    Round,
}

impl Radii {
    /// 每一档乘 `roundness`：1 照常，0 全是直角（不喜欢圆角的用户）。圆钮、单选这些本来就是圆的不在其中。
    pub fn scaled(self, roundness: f32) -> Radii {
        let scale = |radius: f32| radius * roundness.max(0.0);
        Radii {
            window: scale(self.window),
            card: scale(self.card),
            panel: scale(self.panel),
            popover: scale(self.popover),
            control: scale(self.control),
            inner: scale(self.inner),
            row: scale(self.row),
            tip: scale(self.tip),
            checkbox: scale(self.checkbox),
        }
    }

    /// `corner` 这一档多大（逻辑像素）。[`Corner::Round`] 是无穷大：画的时候夹到短边的一半
    /// （[`crate::PaintCx::corner`]）。
    pub fn of(&self, corner: Corner) -> f32 {
        match corner {
            Corner::Square => 0.0,
            Corner::Window => self.window,
            Corner::Card => self.card,
            Corner::Panel => self.panel,
            Corner::Popover => self.popover,
            Corner::Control => self.control,
            Corner::Inner => self.inner,
            Corner::Row => self.row,
            Corner::Tip => self.tip,
            Corner::Checkbox => self.checkbox,
            Corner::Round => f32::INFINITY,
        }
    }
}

/// 字号的档。字和控件只按档取，不写死数字。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextSize {
    /// 说明、提示、个数、列头。
    Caption,
    /// 正文、控件里的字。
    #[default]
    Body,
    /// 一组的小标题、侧栏顶上的名字。
    Heading,
    /// 对话框的标题。
    Title,
    /// 一页的标题。
    Headline,
    /// 一页里最大的那行（主窗口当前位置、关于页的程序名）。
    Display,
}

impl TextSize {
    /// 这一档默认的粗细：标题一类中等，正文、说明常规。只用这两种：很多中文字体没有更粗的字重。
    pub fn weight(self) -> FontWeight {
        match self {
            TextSize::Caption | TextSize::Body => FontWeight::Regular,
            _ => FontWeight::Medium,
        }
    }
}

/// 各档字号（逻辑像素）。相邻两档差约 1.125 倍：差得太少（比如 12.5 对 13.5）看不出是两档，只像没对齐。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextSizes {
    pub caption: f32,
    pub body: f32,
    pub heading: f32,
    pub title: f32,
    pub headline: f32,
    pub display: f32,
}

impl Default for TextSizes {
    fn default() -> Self {
        Self {
            caption: 12.0,
            body: 13.5,
            heading: 15.0,
            title: 17.0,
            headline: 20.0,
            display: 22.0,
        }
    }
}

impl TextSizes {
    pub fn of(&self, size: TextSize) -> f32 {
        match size {
            TextSize::Caption => self.caption,
            TextSize::Body => self.body,
            TextSize::Heading => self.heading,
            TextSize::Title => self.title,
            TextSize::Headline => self.headline,
            TextSize::Display => self.display,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub palette: Palette,
    pub radius: Radii,
    pub text: TextSizes,
    /// 按钮、输入框的高度。
    pub control_height: f32,
    /// 能点的上面指针什么样：手形，或者普通箭头。真的链接（[`PointerShape::Link`]）不管这个。
    pub clickable_pointer: PointerShape,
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
            text: TextSizes::default(),
            control_height: 36.0,
            clickable_pointer: PointerShape::Pointer,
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
    window: neutral(0.204, 0.004),
    card: neutral(0.231, 0.005),
    raised: neutral(0.255, 0.006),
    high: neutral(0.285, 0.007),
    outline: neutral(0.40, 0.008),
    text: neutral(0.928, 0.003),
    muted: neutral(0.66, 0.009),
    faint: neutral(0.50, 0.007),
    accent: neutral(0.90, 0.004),
    on_accent: neutral(0.22, 0.006),
    accent_soft: neutral(0.37, 0.008),
    on_accent_soft: neutral(0.96, 0.003),
    danger: danger(0.70, 0.11),
    danger_soft: danger(0.32, 0.045),
    selection: neutral(0.90, 0.004).with_alpha(0.30),
    knob: neutral(0.34, 0.006),
    thumb: neutral(0.97, 0.003),
    popover: neutral(0.26, 0.006),
    shadow: Color::rgba(0.0, 0.0, 0.0, 0.40),
    scrim: Color::rgba(0.0, 0.0, 0.0, 0.45),
    inverse: neutral(0.90, 0.004),
    on_inverse: neutral(0.22, 0.005),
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
    code: Tint {
        lightness: 0.80,
        chroma: 0.10,
    },
});

static LIGHT: LazyLock<Palette> = LazyLock::new(|| Palette {
    window: neutral(0.967, 0.002),
    card: neutral(1.0, 0.0),
    raised: neutral(0.975, 0.002),
    high: neutral(0.946, 0.003),
    outline: neutral(0.82, 0.005),
    text: neutral(0.235, 0.006),
    muted: neutral(0.538, 0.01),
    faint: neutral(0.72, 0.006),
    accent: neutral(0.25, 0.006),
    on_accent: neutral(0.99, 0.003),
    accent_soft: neutral(0.85, 0.005),
    on_accent_soft: neutral(0.18, 0.006),
    danger: danger(0.56, 0.14),
    danger_soft: danger(0.94, 0.025),
    selection: neutral(0.25, 0.006).with_alpha(0.30),
    knob: neutral(1.0, 0.0),
    thumb: neutral(1.0, 0.0),
    popover: neutral(1.0, 0.0),
    shadow: Color::oklch(0.25, 0.01, ACCENT_HUE).with_alpha(0.10),
    scrim: Color::oklch(0.20, 0.01, ACCENT_HUE).with_alpha(0.28),
    inverse: neutral(0.28, 0.005),
    on_inverse: neutral(0.96, 0.002),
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
    code: Tint {
        lightness: 0.50,
        chroma: 0.13,
    },
});

/// 两种不透明颜色的对比度：相对亮度大的加 0.05 比小的加 0.05（无障碍标准的算法）。
#[cfg(test)]
pub(crate) fn contrast(one: Color, other: Color) -> f32 {
    let luminance = |color: Color| {
        let linear = |value: f32| match value <= 0.04045 {
            true => value / 12.92,
            false => ((value + 0.055) / 1.055).powf(2.4),
        };
        0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
    };
    let (one, other) = (luminance(one), luminance(other));
    (one.max(other) + 0.05) / (one.min(other) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 代码高亮的每种记号在深浅两套代码块的底（`raised`）上都看得清，种类不同的颜色分得开。
    #[test]
    fn every_syntax_color_reads_on_code_backgrounds() {
        let kinds = [
            TokenKind::Comment,
            TokenKind::String,
            TokenKind::Escape,
            TokenKind::Number,
            TokenKind::Constant,
            TokenKind::Keyword,
            TokenKind::Type,
            TokenKind::Function,
            TokenKind::Tag,
            TokenKind::Attribute,
            TokenKind::Heading,
            TokenKind::Link,
            TokenKind::Invalid,
            TokenKind::Inserted,
            TokenKind::Deleted,
        ];
        for (name, palette) in [("深色", *DARK), ("浅色", *LIGHT)] {
            for kind in kinds {
                let read = contrast(palette.syntax(kind), palette.raised);
                assert!(read >= 4.5, "{name}：{kind:?} 对比度 {read:.2}");
            }
            assert_ne!(
                palette.syntax(TokenKind::Keyword),
                palette.syntax(TokenKind::String)
            );
        }
    }

    /// 列表、侧栏里选中的那一项和指针停着的那一项一眼分得出（原来两种底对比度只有 1.01–1.14）。
    #[test]
    fn a_selected_entry_stands_out_from_a_hovered_one() {
        for (name, palette) in [("深色", *DARK), ("浅色", *LIGHT)] {
            for back in [palette.window, palette.card] {
                let hovered = back.over(palette.state_layer(crate::glow::LAYER));
                let apart = contrast(palette.accent_soft, hovered);
                let read = contrast(palette.on_accent_soft, palette.accent_soft);
                assert!(apart >= 1.25, "{name}：选中和悬停只差 {apart:.2}");
                assert!(read >= 4.5, "{name}：选中的字对比度 {read:.2}");
            }
        }
    }

    /// 选中的字在深浅两套、哪种底上都看得出选中了（原来垫的强调色淡底和输入框的底对比度只有 1.07），字照样看得清。
    #[test]
    fn selected_text_stands_out_on_every_surface() {
        for (name, palette) in [("深色", *DARK), ("浅色", *LIGHT)] {
            for back in [palette.window, palette.card, palette.raised, palette.high] {
                let selected = back.over(palette.selection);
                let shown = contrast(selected, back);
                let read = contrast(palette.text, selected);
                assert!(shown >= 1.8, "{name}：选中的和底只差 {shown:.2}");
                assert!(read >= 4.5, "{name}：选中的字对比度 {read:.2}");
            }
        }
    }
}
