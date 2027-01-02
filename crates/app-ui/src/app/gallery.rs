//! 画廊：一次看一项，中间一张大的，底下一条小的。条目、选中和列表、图标网格是同一份行流；大的那张是哪一项在这里定，
//! 画的是主窗口里那一份预览（[`super::main_window_preview`]）。

use bennu_preview::preview::ImagePreviewContent;
use file_core::{DirectoryEntry, FileKind};
use thumbnails::{ThumbnailKey, ThumbnailRequest};

use super::folder_photos::folder_photo_edge;
use super::main_window_preview::PreviewSpot;
use super::FileBrowser;
use crate::model::{
    BrowserPaneId, BrowserViewMode, Message, PreviewContent, PreviewSize, PreviewState,
};
use crate::task::Task;
use crate::thumbnail_cache::{ThumbnailPriority, ThumbnailPurpose, PREVIEW_THUMBNAIL_MAX_EDGE};

/// 小图的图标边长、一格的内边距（逻辑像素）。
pub(crate) const FILM_ICON: f32 = 56.0;
pub(crate) const FILM_PADDING: f32 = 8.0;
/// 没有预览可看的（文件夹、不认识的文件）画多大的图标。
pub(crate) const LARGE_ICON: f32 = 160.0;
/// 大图下面两行字（名字、类型和大小）连同上下的空一共多高。
pub(crate) const CAPTION_HEIGHT: f32 = 60.0;
/// 大图四周的留白。
pub(crate) const PICTURE_PADDING: f32 = 12.0;

/// 小图那一条连滚动条多高。
pub(crate) const FILM_HEIGHT: f32 = FILM_ICON + 2.0 * FILM_PADDING + 14.0;
/// 估大图多大时最小的边：窗口再小也有个能算的尺寸。
const LEAST_EDGE: f32 = 160.0;

/// 会话只有一份，分屏里另一边的画廊要画的东西留在这里。
#[derive(Debug, Default)]
pub(super) struct GalleryPictures {
    /// 会话离开时正看着的原图：一个窗格最多一张。
    kept: Vec<ImagePreviewContent>,
    /// 要过的那几张大缩略图。
    wanted: Vec<ThumbnailKey>,
}

/// 不是先顶上的缩略图。
fn is_original(image: &ImagePreviewContent) -> bool {
    match image {
        ImagePreviewContent::OriginalRaster { .. } | ImagePreviewContent::OriginalSvg { .. } => {
            true
        }
        ImagePreviewContent::Thumbnail { .. } => false,
    }
}

impl FileBrowser {
    /// 窗格 `pane_id` 是画廊时大的那张是哪一项：光标那一项；没选着东西时是第一项，只给看，不替用户选上（一按删除键
    /// 会删掉没点过的）。右键菜单开着时照原来选的那一项，不跟着菜单换。一项都没有时没有。
    pub(crate) fn gallery_item(&self, pane_id: BrowserPaneId) -> Option<usize> {
        let pane = self.pane_view(pane_id).expect("画的窗格都是现在有的");
        let items = self.list_items(pane_id);
        let focused = self.shown_choice(pane_id).focus;
        focused
            .and_then(|path| items.item_of_path(pane, path))
            .or_else(|| {
                (0..items.item_count()).find(|&item| items.entry_shown_at(pane, item).is_some())
            })
    }

    pub(super) fn gallery_entry(&self, pane_id: BrowserPaneId) -> Option<&DirectoryEntry> {
        let pane = self.pane_view(pane_id).expect("画的窗格都是现在有的");
        let item = self.gallery_item(pane_id)?;
        Some(self.list_items(pane_id).item_entry(pane, item))
    }

    /// 正用的窗格换了，会话跟着过去：刚才看着的那张清楚的图留在手上，让出来的画廊接着画它（画廊里看的不是它的，
    /// [`Self::sync_gallery_pictures`] 马上放掉）。过来的这边也是画廊时从头读，不拿那边的图垫着。
    pub(super) fn move_gallery_session(&mut self) {
        if let Some(PreviewState::Ready(PreviewContent::Image(image))) =
            &self.preview_engine.preview
        {
            if is_original(image) {
                self.gallery_pictures.kept.push(image.clone());
            }
        }
        if self.preview_spot() == Some(PreviewSpot::Gallery) {
            self.clear_main_window_preview();
        }
    }

    /// 窗格 `pane_id` 的画廊里大的那张是留在手上的那张时画它：会话不在这里，或者刚拿回来、还只读到缩略图。
    pub(crate) fn kept_gallery_picture(
        &self,
        pane_id: BrowserPaneId,
    ) -> Option<&ImagePreviewContent> {
        let tab = self.pane_tab(pane_id);
        if self.gallery_pictures.kept.is_empty() || tab.view_mode() != BrowserViewMode::Gallery {
            return None;
        }
        let shown = self.gallery_entry(pane_id)?.path();
        let waiting = match &self.preview_engine.preview {
            None | Some(PreviewState::Loading(_)) => true,
            Some(PreviewState::Ready(PreviewContent::Image(image))) => !is_original(image),
            Some(
                PreviewState::Ready(_)
                | PreviewState::DownloadingRemoteFile(_)
                | PreviewState::ImageError { .. }
                | PreviewState::Error(_),
            ) => false,
        };
        let kept = self.gallery_pictures.kept.iter();
        kept.rev()
            .find(|kept| kept.path() == shown)
            .filter(|_| pane_id != self.active_pane_id() || waiting)
    }

    /// 大的那张要的缩略图。文件夹露出里面的照片；分屏里没在用的画廊不画预览（会话在正用的那个窗格）：看过的画留在手上的
    /// 那张，没看过的（恢复的会话）画缩略图。没有画廊画着的不留。每次更新的出口问一次，换了才去要。
    pub(super) fn sync_gallery_pictures(&mut self) -> Task<Message> {
        let panes = self.pane_layout.visible_pane_ids();
        let drawn = (panes.iter()).filter_map(|pane| self.kept_gallery_picture(*pane).cloned());
        let drawn = drawn.collect();
        self.gallery_pictures.kept = drawn;
        let requests: Vec<ThumbnailRequest> = (panes.iter())
            .filter(|pane| self.pane_tab(**pane).view_mode() == BrowserViewMode::Gallery)
            .flat_map(|pane| self.large_picture_requests(*pane))
            .collect();
        let wanted: Vec<_> = requests.iter().map(ThumbnailRequest::key).collect();
        if self.gallery_pictures.wanted == wanted {
            return Task::none();
        }
        self.gallery_pictures.wanted = wanted;
        for request in requests {
            self.enqueue_thumbnail_request(
                request,
                ThumbnailPurpose::List,
                ThumbnailPriority::Visible,
            );
        }
        self.pump_thumbnail_queue()
    }

    fn large_picture_requests(&self, pane: BrowserPaneId) -> Vec<ThumbnailRequest> {
        let Some(entry) = self.gallery_entry(pane) else {
            return Vec::new();
        };
        if entry.followed_kind() == FileKind::Directory {
            let edge = folder_photo_edge(LARGE_ICON).expect("大的那张露得出照片");
            return self.folder_photos.requests(entry.path(), edge);
        }
        if pane == self.active_pane_id() || self.kept_gallery_picture(pane).is_some() {
            return Vec::new();
        }
        let request = ThumbnailRequest::for_entry(entry, PREVIEW_THUMBNAIL_MAX_EDGE);
        request.into_iter().collect()
    }

    /// 刚换成画廊、外壳还没量时估大图多大：解图、排文档的页宽先按它，量到了再按量的补。
    pub(super) fn gallery_picture_estimate(&self) -> PreviewSize {
        let panes = self.pane_layout.visible_pane_ids().len() as f32;
        let width = (self.main_content_width() - self.right_dock_layout_width()) / panes;
        let height = self.main_window_height
            - self.main_toolbar_height()
            - self.bottom_drawer_height()
            - CAPTION_HEIGHT
            - FILM_HEIGHT;
        PreviewSize {
            width: (width - 2.0 * PICTURE_PADDING).max(LEAST_EDGE),
            height: (height - 2.0 * PICTURE_PADDING).max(LEAST_EDGE),
        }
    }
}

#[cfg(test)]
#[path = "gallery_tests.rs"]
mod tests;
