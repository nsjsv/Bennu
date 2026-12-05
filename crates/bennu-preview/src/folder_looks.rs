//! 文件夹样式在界面上的样子：上了色的文件夹图标、叠在里面的小图标、它们的名字。存储和读法在
//! `file_core::folder_style`；颜色和标签同一套色块（`TagColorLook`）。主程序和选择窗共用。

use bennu_localization::tr;
use bennu_theme::file_icons::FileIcon;
use bennu_theme::icons::IconSymbol;
use file_core::{FolderEmblem, FolderStyle, TagColor};
use iced::widget::{container, svg, Stack};
use iced::{Color, Element, Length, Padding, Theme};

use crate::tag_looks::TagColorLook;

/// 图标着色：没上色的文件夹、小图标按所在行的色调画（选中行、普通行）。
pub type IconToneStyle = fn(&Theme, svg::Status) -> svg::Style;

/// 小图标占文件夹图标的比例：再大就压住文件夹的轮廓，再小在列表那档（18 像素）里认不出来。
const EMBLEM_SCALE: f32 = 0.5;
/// 小图标往下挪这么多（按图标边长算）：文件夹的身子在下半截，放正中会压住上面的耳朵。
const EMBLEM_DROP: f32 = 0.12;

pub fn emblem_symbol(emblem: FolderEmblem) -> IconSymbol {
    match emblem {
        FolderEmblem::Music => IconSymbol::Music,
        FolderEmblem::Videos => IconSymbol::Video,
        FolderEmblem::Pictures => IconSymbol::FileImage,
        FolderEmblem::Documents => IconSymbol::FileText,
        FolderEmblem::Code => IconSymbol::FileCode,
        FolderEmblem::Downloads => IconSymbol::Download,
        FolderEmblem::Favorite => IconSymbol::Star,
        FolderEmblem::Terminal => IconSymbol::Terminal,
        FolderEmblem::Home => IconSymbol::House,
        FolderEmblem::Private => IconSymbol::Lock,
        FolderEmblem::Bookmark => IconSymbol::Bookmark,
        FolderEmblem::Tag => IconSymbol::Tag,
    }
}

pub fn emblem_label(emblem: FolderEmblem) -> String {
    match emblem {
        FolderEmblem::Music => tr!("Music"),
        FolderEmblem::Videos => tr!("Videos"),
        FolderEmblem::Pictures => tr!("Pictures"),
        FolderEmblem::Documents => tr!("Documents"),
        FolderEmblem::Code => tr!("Code"),
        FolderEmblem::Downloads => tr!("Downloads"),
        FolderEmblem::Favorite => tr!("Favorite"),
        FolderEmblem::Terminal => tr!("Terminal"),
        FolderEmblem::Home => tr!("Home"),
        FolderEmblem::Private => tr!("Private"),
        FolderEmblem::Bookmark => tr!("Bookmark"),
        FolderEmblem::Tag => tr!("Tag"),
    }
}

/// 侧栏、地址栏里设了颜色、小图标的文件夹图标（和旁边的界面图标一样是线条图标；文件列表里的
/// 见 `styled_entry_folder_icon`）。封面走缩略图，不在这里。选中时颜色照旧：选中的底色上也认得出是
/// 哪种颜色的文件夹。
pub fn styled_folder_icon<Message: 'static>(
    style: &FolderStyle,
    tone: IconToneStyle,
    size: f32,
    opacity: f32,
) -> Element<'static, Message> {
    let folder = IconSymbol::Folder.view(size).opacity(opacity);
    let folder: Element<'static, Message> = match style.color {
        Some(color) => folder
            .style(move |theme: &Theme, _status| svg::Style {
                color: Some(color.color(theme)),
            })
            .into(),
        None => folder.style(tone).into(),
    };
    let Some(emblem) = style.emblem else {
        return folder;
    };
    let emblem = emblem_symbol(emblem)
        .view((size * EMBLEM_SCALE).round())
        .opacity(opacity)
        .style(tone);
    Stack::with_children([
        folder,
        container(emblem)
            .width(Length::Fixed(size))
            .height(Length::Fixed(size))
            .center_x(Length::Fixed(size))
            .center_y(Length::Fixed(size))
            .padding(Padding::default().top(size * EMBLEM_DROP))
            .into(),
    ])
    .width(Length::Fixed(size))
    .height(Length::Fixed(size))
    .into()
}

/// 主题文件夹本来的蓝灰色（`folder.svg`）。
const MATERIAL_FOLDER_COLOR: Color = Color::from_rgb(
    0x90 as f32 / 255.0,
    0xa4 as f32 / 255.0,
    0xae as f32 / 255.0,
);
/// 小图标往白色调这么多：主题里自带图案的文件夹（`folder-src` 绿底浅绿图案）就是这个比例。
const EMBLEM_LIGHTEN: f32 = 0.7;

/// 文件列表、网格、三栏里设了颜色、小图标的文件夹：主题的实心文件夹染成设的颜色（没设颜色的用
/// 主题本来的蓝灰色），小图标用同一颜色调浅，和主题里自带图案的文件夹一个画法。`open` 是三栏里
/// 展开着的那一格。选中时颜色照旧。
pub fn styled_entry_folder_icon<Message: 'static>(
    style: &FolderStyle,
    open: bool,
    size: f32,
    opacity: f32,
) -> Element<'static, Message> {
    let color = style.color;
    let shape = if open {
        FileIcon::FOLDER.opened()
    } else {
        FileIcon::FOLDER
    };
    let folder: Element<'static, Message> = shape
        .tinted_view(size)
        .opacity(opacity)
        .style(move |theme: &Theme, _status| svg::Style {
            color: Some(entry_folder_color(color, theme)),
        })
        .into();
    let Some(emblem) = style.emblem else {
        return folder;
    };
    let emblem = emblem_symbol(emblem)
        .view((size * EMBLEM_SCALE).round())
        .opacity(opacity)
        .style(move |theme: &Theme, _status| svg::Style {
            color: Some(lighten(entry_folder_color(color, theme), EMBLEM_LIGHTEN)),
        });
    Stack::with_children([
        folder,
        container(emblem)
            .width(Length::Fixed(size))
            .height(Length::Fixed(size))
            .center_x(Length::Fixed(size))
            .center_y(Length::Fixed(size))
            .padding(Padding::default().top(size * EMBLEM_DROP))
            .into(),
    ])
    .width(Length::Fixed(size))
    .height(Length::Fixed(size))
    .into()
}

fn entry_folder_color(color: Option<TagColor>, theme: &Theme) -> Color {
    color.map_or(MATERIAL_FOLDER_COLOR, |color| color.color(theme))
}

fn lighten(color: Color, amount: f32) -> Color {
    Color {
        r: color.r + (1.0 - color.r) * amount,
        g: color.g + (1.0 - color.g) * amount,
        b: color.b + (1.0 - color.b) * amount,
        a: color.a,
    }
}
