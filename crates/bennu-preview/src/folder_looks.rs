//! 文件夹样式在界面上的样子：上了色的文件夹图标、叠在里面的小图标、它们的名字。存储和读法在
//! `file_core::folder_style`；颜色和标签同一套色块（`TagColorLook`）。主程序和选择窗共用。

use bennu_localization::tr;
use bennu_theme::file_icons::{FolderMotive, FolderParts};
use bennu_theme::icons::IconSymbol;
use file_core::FolderEmblem;
use iced::widget::svg;
use iced::{Color, Theme};


/// 图标着色：没上色的文件夹、小图标按所在行的色调画（选中行、普通行）。
pub(crate) type IconToneStyle = fn(&Theme, svg::Status) -> svg::Style;

/// 小图标占文件夹图标的比例：再大就压住文件夹的轮廓，再小在列表那档（18 像素）里认不出来。
pub const EMBLEM_SCALE: f32 = 0.5;
/// 小图标往下挪这么多（按图标边长算）：文件夹的身子在下半截，放正中会压住上面的耳朵。
pub const EMBLEM_DROP: f32 = 0.12;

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

/// 小图案往白色调这么多：主题里自带图案的文件夹（`folder-src` 绿底浅绿图案）就是这个比例。
const MOTIVE_LIGHTEN: f32 = 0.7;

/// 小图标换成的主题小图案，和主题里自带图案的文件夹一个画法（实心、文件夹颜色调浅）。
pub(crate) fn emblem_motive(emblem: FolderEmblem) -> FolderMotive {
    match emblem {
        FolderEmblem::Music => FolderMotive::AUDIO,
        FolderEmblem::Videos => FolderMotive::VIDEO,
        FolderEmblem::Pictures => FolderMotive::IMAGES,
        FolderEmblem::Documents => FolderMotive::DOCS,
        FolderEmblem::Code => FolderMotive::SRC,
        FolderEmblem::Downloads => FolderMotive::DOWNLOAD,
        FolderEmblem::Favorite => FolderMotive::STAR,
        // folder-console 是游戏机，folder-command 才是终端提示符。
        FolderEmblem::Terminal => FolderMotive::COMMAND,
        FolderEmblem::Home => FolderMotive::HOME,
        FolderEmblem::Private => FolderMotive::SECURE,
        FolderEmblem::Bookmark => FolderMotive::BOOKMARK,
        FolderEmblem::Tag => FolderMotive::TAG,
    }
}

/// 设了小图标的用它的图案，没设的留着文件夹本来的（下载的箭头、src 的尖括号）；iced 和 Tondo 的窗口都按它画。
pub fn folder_motive(emblem: Option<FolderEmblem>, parts: FolderParts) -> Option<FolderMotive> {
    emblem.map(emblem_motive).or(parts.motive)
}

/// 单色图案的颜色：设了颜色的用它调浅；没设的用文件夹本来图案的颜色（主题配好的那一档），本来没有
/// 图案或是标志的，用文件夹本来的颜色调浅。
pub fn motive_color(chosen: Option<Color>, parts: FolderParts) -> Color {
    chosen.map_or_else(
        || {
            parts
                .motive
                .and_then(FolderMotive::color)
                .unwrap_or_else(|| lighten(parts.color, MOTIVE_LIGHTEN))
        },
        |color| lighten(color, MOTIVE_LIGHTEN),
    )
}

fn lighten(color: Color, amount: f32) -> Color {
    Color {
        r: color.r + (1.0 - color.r) * amount,
        g: color.g + (1.0 - color.g) * amount,
        b: color.b + (1.0 - color.b) * amount,
        a: color.a,
    }
}

#[cfg(test)]
mod tests {
    use bennu_theme::file_icons::FileIcon;
    use super::*;

    #[test]
    fn color_and_emblem_change_independently() {
        let download = FileIcon::FOLDER_DOWNLOAD
            .folder_parts()
            .expect("folder-download is a folder");
        // 只改颜色：箭头留着，跟着新颜色调浅。
        let red = Color::from_rgb8(0xe5, 0x39, 0x35);
        assert_eq!(folder_motive(None, download), Some(FolderMotive::DOWNLOAD));
        assert_eq!(
            motive_color(Some(red), download),
            lighten(red, MOTIVE_LIGHTEN)
        );
        // 只改小图标：换图案，颜色还是下载文件夹那一档。
        assert_eq!(
            folder_motive(Some(FolderEmblem::Music), download),
            Some(FolderMotive::AUDIO)
        );
        assert_eq!(
            motive_color(None, download),
            FolderMotive::DOWNLOAD.color().unwrap()
        );
    }

    #[test]
    fn a_plain_folder_gets_its_emblem_in_a_lighter_folder_color() {
        let plain = FileIcon::FOLDER.folder_parts().expect("plain folder");
        assert_eq!(folder_motive(None, plain), None);
        assert_eq!(
            folder_motive(Some(FolderEmblem::Favorite), plain),
            Some(FolderMotive::STAR)
        );
        assert_eq!(
            motive_color(None, plain),
            lighten(plain.color, MOTIVE_LIGHTEN)
        );
    }

    #[test]
    fn emblem_motives_are_single_colored() {
        for emblem in FolderEmblem::ALL {
            assert!(emblem_motive(emblem).color().is_some(), "{emblem:?}");
        }
    }
}
