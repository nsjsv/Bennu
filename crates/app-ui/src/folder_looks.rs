//! 文件夹样式在界面上的样子：上了色的文件夹图标、叠在里面的小图标、它们的名字。存储和读法在
//! `file_core::folder_style`；颜色和标签同一套色块（`TagColorLook`）。

use bennu_localization::tr;
use bennu_theme::icons::IconSymbol;
use file_core::{FolderEmblem, FolderStyle};
use iced::widget::{container, Stack};
use iced::{Element, Length, Padding, Theme};

use crate::file_entry_view::{icon_tone_style, FileEntryIconTone};
use crate::model::Message;
use crate::tags::TagColorLook;

/// 小图标占文件夹图标的比例：再大就压住文件夹的轮廓，再小在列表那档（18 像素）里认不出来。
const EMBLEM_SCALE: f32 = 0.5;
/// 小图标往下挪这么多（按图标边长算）：文件夹的身子在下半截，放正中会压住上面的耳朵。
const EMBLEM_DROP: f32 = 0.12;

pub(crate) fn emblem_symbol(emblem: FolderEmblem) -> IconSymbol {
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

pub(crate) fn emblem_label(emblem: FolderEmblem) -> String {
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

/// 设了颜色、小图标的文件夹图标（封面走缩略图，不在这里）。选中时颜色照旧：选中的底色上也认得出是哪种颜色的文件夹。
pub(crate) fn styled_folder_icon(
    style: &FolderStyle,
    tone: FileEntryIconTone,
    size: f32,
    opacity: f32,
) -> Element<'static, Message> {
    let folder = IconSymbol::Folder.view(size).opacity(opacity);
    let folder: Element<'static, Message> = match style.color {
        Some(color) => folder
            .style(move |theme: &Theme, _status| iced::widget::svg::Style {
                color: Some(color.color(theme)),
            })
            .into(),
        None => folder.style(icon_tone_style(tone)).into(),
    };
    let Some(emblem) = style.emblem else {
        return folder;
    };
    let emblem = emblem_symbol(emblem)
        .view((size * EMBLEM_SCALE).round())
        .opacity(opacity)
        .style(icon_tone_style(tone));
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
