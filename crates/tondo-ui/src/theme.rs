//! 主题：颜色角色、圆角档位、字号。控件只从这里取，不写死数字。
//!
//! 默认是一张连续的纸：窗口底（侧栏）和内容区只差一档明度，不靠线、不靠浮起的卡片分层；灰几乎不带颜色，
//! 略偏冷。界面本身只用黑白灰：选中是亮一档的灰，强调色是墨色（深色主题里近白、浅色里近黑），开着的开关、
//! 勾选、主按钮、焦点都用它。颜色留给内容（文件夹、文件类型、标签、照片）。
//! 颜色都在 OKLCH 里按明度分档算出来，深浅两套对得齐。
//!
//! 窗口透明时后面可能很亮也可能很暗，窗口底跟着变。所以垫在底上的灰（按钮、输入框、卡片、边线）和选中的淡底是半透明的
//! 一层，不是实色：后面是什么都比底深（浅）同样一档。实色的话，深色窗口后面一亮，选中的和底就成了同一个颜色。
//! 字和强调色按最难看清的那种底定深浅。

use std::sync::LazyLock;

use tondo::{Backdrop, Color, FontWeight, PointerShape};

use crate::highlight::TokenKind;

/// 灰带的那一点点色相（OKLCH 角度）：略偏冷的灰。
const ACCENT_HUE: f32 = 265.0;
const DANGER_HUE: f32 = 25.0;

/// 窗口透明时，窗口底看得见后面几成（[`Palette::see_through`]）；内容那张纸看得见的是它的几成：纸上的字多，实一些。
const SEE_THROUGH: f32 = 0.18;
const SHEET_SHARE: f32 = 4.0 / 9.0;

/// 颜色角色。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Window,
    /// 窗口里放内容的那张纸，方的一整块，只垫在窗口底上：颜色是 [`Self::Card`]，窗口透明时它也透一点，比窗口底
    /// 实，字看得清。
    Sheet,
    /// 悬浮的侧栏（[`crate::Split::floating`]）：浮在 [`Self::Sheet`] 上的圆角面板，窗口透明时和窗口底一样透，比四周的纸
    /// 更看得见后面。纸上的内容滑到它底下时它是毛玻璃，糊开了透出来。
    Rail,
    Card,
    /// 底上浅浅一层、再深一层的灰（卡片；按钮、输入框）：半透明，垫在哪种底上都看得出来。
    Raised,
    High,
    Outline,
    Text,
    Muted,
    Faint,
    Accent,
    /// 强调色的字、线条图标：和强调色一个色相，垫在选中的淡底上也看得清。
    AccentInk,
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
    /// 侧栏的底（[`Tone::Rail`]）。
    pub rail: Color,
    /// 透明的窗口，窗口底和悬浮的侧栏看得见后面几成（0 不透）。
    pub see_through: f32,
    /// 底上浅浅一层、再深一层的灰，和更深的边线：半透明（见模块说明）。
    pub raised: Color,
    pub high: Color,
    pub outline: Color,
    pub text: Color,
    pub muted: Color,
    pub faint: Color,
    pub accent: Color,
    /// 强调色的字、线条图标（[`Tone::AccentInk`]）。
    pub accent_ink: Color,
    pub on_accent: Color,
    /// 选中的那一项（列表的行、侧栏的项）垫的那一层，半透明。
    pub accent_soft: Color,
    pub on_accent_soft: Color,
    pub danger: Color,
    /// 警示的卡片、按钮垫的那一层，半透明。
    pub danger_soft: Color,
    /// 选中的字底下垫的那层：强调色半透明，垫在输入框、卡片、窗口哪种底上都看得出，字照样看得清。
    /// `accent_soft` 和输入框的底只差一点亮度，选中了像没选。
    pub selection: Color,
    /// 分段控件里选中的那块：比底下那层亮（深色的是半透明的一层）。
    pub knob: Color,
    /// 开关、滑块的圆钮：深浅两套都近白，底下垫一点影子，像一颗实在的钮。
    pub thumb: Color,
    /// 下拉菜单这种浮在上面的面板。
    pub popover: Color,
    /// 浮在内容上的条（[`crate::hover_overlay`]）是毛玻璃，`popover` 盖多浓（0–1）：底下是什么颜色都可能，盖到正文在
    /// 一片白、一片黑上都看得清为止，剩下的都透出来。
    pub bar_tint: f32,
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

/// 窗口里垫在最底下的几种底，透明窗口的带着透明度。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grounds {
    pub window: Color,
    /// 内容那张纸（[`Tone::Sheet`]）。
    pub sheet: Color,
    /// 悬浮的侧栏（[`Tone::Rail`]）。
    pub rail: Color,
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

    /// 窗口底、内容那张纸、悬浮的侧栏在 `backdrop` 的窗口里是什么颜色。
    pub fn grounds(&self, backdrop: Backdrop) -> Grounds {
        let solid = Grounds {
            window: self.window,
            sheet: self.card,
            rail: self.tone(Tone::Rail),
        };
        match backdrop {
            Backdrop::Opaque => solid,
            Backdrop::Translucent | Backdrop::Blurred => Grounds {
                window: solid.window.with_alpha(1.0 - self.see_through),
                sheet: solid.sheet.with_alpha(1.0 - self.see_through * SHEET_SHARE),
                rail: solid.rail.with_alpha(1.0 - self.see_through),
            },
        }
    }

    pub fn tone(&self, tone: Tone) -> Color {
        match tone {
            Tone::Window => self.window,
            Tone::Sheet | Tone::Card => self.card,
            Tone::Rail => self.rail,
            Tone::Raised => self.raised,
            Tone::High => self.high,
            Tone::Outline => self.outline,
            Tone::Text => self.text,
            Tone::Muted => self.muted,
            Tone::Faint => self.faint,
            Tone::Accent => self.accent,
            Tone::AccentInk => self.accent_ink,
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
            rail: mix(self.rail, other.rail),
            // 拖着滑杆调的，跟着手走，不渐变。
            see_through: other.see_through,
            raised: mix(self.raised, other.raised),
            high: mix(self.high, other.high),
            outline: mix(self.outline, other.outline),
            text: mix(self.text, other.text),
            muted: mix(self.muted, other.muted),
            faint: mix(self.faint, other.faint),
            accent: mix(self.accent, other.accent),
            accent_ink: mix(self.accent_ink, other.accent_ink),
            on_accent: mix(self.on_accent, other.on_accent),
            accent_soft: mix(self.accent_soft, other.accent_soft),
            on_accent_soft: mix(self.on_accent_soft, other.on_accent_soft),
            danger: mix(self.danger, other.danger),
            danger_soft: mix(self.danger_soft, other.danger_soft),
            selection: mix(self.selection, other.selection),
            knob: mix(self.knob, other.knob),
            thumb: mix(self.thumb, other.thumb),
            popover: mix(self.popover, other.popover),
            bar_tint: self.bar_tint + (other.bar_tint - self.bar_tint) * t,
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

/// 默认的 [`Theme::control_height`]。
pub const CONTROL_HEIGHT: f32 = 36.0;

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

    /// 高 `height`（物理像素）的按钮用多大的圆角（逻辑像素）：垫在一组的底上的矮一截，圆角跟着小一档，和底的圆角同心。
    pub(crate) fn button_radius(&self, height: i32, scale: f32) -> f32 {
        match (height as f32) < (self.control_height * scale).round() {
            true => self.radius.inner,
            false => self.radius.control,
        }
    }

    /// 深浅之间的过渡，`t` = 0 深色，1 浅色。
    pub fn between(t: f32) -> Self {
        Self::with_palette(DARK.mix(&LIGHT, t))
    }

    /// 从这套主题过渡到 `other` 走到 `t`：颜色渐变，窗口的圆角一路变；别的尺寸直接用 `other` 的，变一点就要重排。
    pub fn mix(&self, other: &Theme, t: f32) -> Theme {
        Theme {
            palette: self.palette.mix(&other.palette, t),
            radius: Radii {
                window: self.radius.window + (other.radius.window - self.radius.window) * t,
                ..other.radius
            },
            ..*other
        }
    }

    fn with_palette(palette: Palette) -> Self {
        Self {
            palette,
            radius: Radii::default(),
            text: TextSizes::default(),
            control_height: CONTROL_HEIGHT,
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
    rail: neutral(0.928, 0.003)
        .with_alpha(0.035)
        .laid_on(neutral(0.231, 0.005)),
    see_through: SEE_THROUGH,
    raised: neutral(0.928, 0.003).with_alpha(0.035),
    high: neutral(0.928, 0.003).with_alpha(0.075),
    outline: neutral(0.928, 0.003).with_alpha(0.22),
    text: neutral(0.928, 0.003),
    muted: neutral(0.70, 0.009),
    faint: neutral(0.57, 0.007),
    accent: neutral(0.90, 0.004),
    accent_ink: neutral(0.90, 0.004),
    on_accent: neutral(0.22, 0.006),
    accent_soft: neutral(0.90, 0.004).with_alpha(0.16),
    on_accent_soft: neutral(0.96, 0.003),
    danger: danger(0.75, 0.11),
    danger_soft: danger(0.70, 0.11).with_alpha(0.16),
    selection: neutral(0.90, 0.004).with_alpha(0.30),
    knob: neutral(0.928, 0.003).with_alpha(0.10),
    thumb: neutral(0.97, 0.003),
    popover: neutral(0.26, 0.006),
    bar_tint: 0.70,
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
    rail: neutral(0.235, 0.006)
        .with_alpha(0.04)
        .laid_on(neutral(1.0, 0.0)),
    see_through: SEE_THROUGH,
    raised: neutral(0.235, 0.006).with_alpha(0.04),
    high: neutral(0.235, 0.006).with_alpha(0.08),
    outline: neutral(0.235, 0.006).with_alpha(0.26),
    text: neutral(0.235, 0.006),
    muted: neutral(0.52, 0.01),
    faint: neutral(0.64, 0.006),
    accent: neutral(0.25, 0.006),
    accent_ink: neutral(0.25, 0.006),
    on_accent: neutral(0.99, 0.003),
    accent_soft: neutral(0.25, 0.006).with_alpha(0.18),
    on_accent_soft: neutral(0.18, 0.006),
    danger: danger(0.525, 0.14),
    danger_soft: danger(0.54, 0.14).with_alpha(0.11),
    selection: neutral(0.25, 0.006).with_alpha(0.30),
    knob: neutral(1.0, 0.0),
    thumb: neutral(1.0, 0.0),
    popover: neutral(1.0, 0.0),
    bar_tint: 0.55,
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
                let back = palette.card.over(palette.raised);
                let read = palette.syntax(kind).contrast(back);
                assert!(read >= 4.5, "{name}：{kind:?} 对比度 {read:.2}");
            }
            assert_ne!(
                palette.syntax(TokenKind::Keyword),
                palette.syntax(TokenKind::String)
            );
        }
    }

    /// 选中的字在深浅两套、哪种底上都看得出选中了（原来垫的强调色淡底和输入框的底对比度只有 1.07），字照样看得清。
    #[test]
    fn selected_text_stands_out_on_every_surface() {
        for (name, palette) in [("深色", *DARK), ("浅色", *LIGHT)] {
            let on_card = |layer: Color| palette.card.over(layer);
            let (raised, high) = (on_card(palette.raised), on_card(palette.high));
            for back in [palette.window, palette.card, raised, high] {
                let selected = back.over(palette.selection);
                let shown = selected.contrast(back);
                let read = palette.text.contrast(selected);
                assert!(shown >= 1.8, "{name}：选中的和底只差 {shown:.2}");
                assert!(read >= 4.5, "{name}：选中的字对比度 {read:.2}");
            }
        }
    }
}
