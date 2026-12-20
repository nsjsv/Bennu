use std::path::Path;

use bennu_ui_types::image;

use crate::app::FileBrowser;
use bennu_preview::entry_icons::{file_entry_icon, file_kind_solid_symbol, EntryIcon};
use bennu_theme::file_icons::{FileIcon, FileIconStyle};
use bennu_theme::icons::IconSymbol;

/// 拖拽预览里一个条目的图标。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DragEntryIcon {
    /// 和列表里同一套图标；单色图标设置下是实心的文件、文件夹（`file_kind_solid_symbol`）。
    Entry(EntryIcon),
    /// 指向的东西不在了的符号链接：警告色的三角（界面图标）。
    BrokenLink,
}

impl FileBrowser {

    /// 拖拽预览图标:彩色图标和列表里同一个;单色图标用实心的文件、文件夹(中空线条图标叠放会
    /// 互相穿透,实心形状靠遮挡产生层次);损坏的符号链接显示警告。
    pub(crate) fn file_drag_icon(&self, path: &Path) -> DragEntryIcon {
        let style = self.user_config().file_icon_style;
        match self.entry_for_path(path) {
            Some(entry) if entry.is_broken_symlink() => DragEntryIcon::BrokenLink,
            Some(entry) => DragEntryIcon::Entry(match style {
                FileIconStyle::Colored => file_entry_icon(style, entry),
                FileIconStyle::Monochrome => {
                    EntryIcon::Monochrome(file_kind_solid_symbol(entry.followed_kind()))
                }
            }),
            None => DragEntryIcon::Entry(match style {
                FileIconStyle::Colored => EntryIcon::Colored(FileIcon::FILE),
                FileIconStyle::Monochrome => EntryIcon::Monochrome(IconSymbol::FileSolid),
            }),
        }
    }

    /// 拖拽组内文件夹与文件的数量,聚合预览文案用。
    pub(crate) fn file_drag_group_counts(&self) -> (usize, usize) {
        let Some(drag) = self.file_drag.as_ref() else {
            return (0, 0);
        };
        match drag.sources {}
    }

    /// 拖拽预览的缩略图:按各视图的源尺寸依次命中缓存;文件夹与
    /// 尚未生成缩略图的条目回退到类型图标(None)。
    pub(crate) fn drag_preview_thumbnail(&self, path: &Path) -> Option<image::Handle> {
        let entry = self.entry_for_path(path)?;
        let candidate_edges = [
            crate::thumbnail_cache::LIST_THUMBNAIL_EDGE,
            crate::thumbnail_cache::COLUMN_THUMBNAIL_EDGE,
            self.user_config().icons_icon_edge().saturating_mul(2),
        ];
        candidate_edges
            .iter()
            .find_map(|edge| self.thumbnail_cache.ready_for_entry(entry, *edge))
            .map(|thumbnail| thumbnail.handle.clone())
    }
}

#[cfg(test)]
mod tests {
    
    
    
    
    
    
    
    

}
