//! 图片信息层：按钮或 I 键开关；开着时每张图到了就在后台读它的文件头（拍摄参数等），
//! 换图后信息层留着，接着显示下一张的。

use std::sync::Arc;

use crate::task::Task;

use crate::commands::preview::image_info_command;
use crate::preview::{ImageInfo, PreviewContent, PreviewState};
use crate::preview_message::PreviewMessage;

impl super::PreviewEngine {
    pub(crate) fn toggle_image_info(&mut self) -> Task<PreviewMessage> {
        self.image_info_visible = !self.image_info_visible;
        self.request_image_info()
    }

    /// 信息层开着、显示的这张还没读过就去读。
    pub(crate) fn request_image_info(&mut self) -> Task<PreviewMessage> {
        if !self.image_info_visible || !self.preview_load_surface.shows_media_extras() {
            return Task::none();
        }
        let Some(PreviewState::Ready(PreviewContent::Image(content))) = &self.preview else {
            return Task::none();
        };
        let Some((path, kind)) = content.shown_source() else {
            return Task::none();
        };
        if self
            .image_info
            .as_ref()
            .is_some_and(|info| info.path == path)
        {
            return Task::none();
        }
        image_info_command(path.to_path_buf(), kind)
    }

    pub(crate) fn accept_image_info(&mut self, info: Arc<ImageInfo>) -> Task<PreviewMessage> {
        if self.shown_image_path() == Some(info.path.as_path()) {
            self.image_info = Some(info);
        }
        Task::none()
    }

    /// 视图用：信息层开着并且读到的是显示的这张。
    pub(crate) fn visible_image_info(&self) -> Option<&ImageInfo> {
        let info = self.image_info.as_deref()?;
        (self.image_info_visible && self.shown_image_path() == Some(info.path.as_path()))
            .then_some(info)
    }

    fn shown_image_path(&self) -> Option<&std::path::Path> {
        match &self.preview {
            Some(PreviewState::Ready(PreviewContent::Image(content))) => {
                content.shown_source().map(|(path, _)| path)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use crate::engine::test_support::test_engine;
    use crate::engine::{PreviewEngine, PreviewLoadSurface};
    use crate::preview::{ImageInfo, ImagePreviewContent, PreviewContent, PreviewState};

    fn engine_showing(surface: PreviewLoadSurface, path: &str) -> PreviewEngine {
        let mut engine = test_engine(surface);
        engine.preview = Some(PreviewState::Ready(PreviewContent::Image(
            ImagePreviewContent::OriginalRaster {
                path: PathBuf::from(path),
                raster_handle: bennu_ui_types::image::Handle::from_rgba(1, 1, vec![0; 4]),
                placeholder_handle: bennu_ui_types::image::Handle::from_rgba(1, 1, vec![0; 4]),
                width: 10,
                height: 10,
                pixel_width: 10,
                has_alpha: false,
            },
        )));
        engine
    }

    fn info(path: &str) -> Arc<ImageInfo> {
        Arc::new(ImageInfo {
            path: PathBuf::from(path),
            facts: Default::default(),
            byte_len: 7,
        })
    }

    #[test]
    fn info_shows_only_for_the_image_it_was_read_from() {
        let mut engine = engine_showing(PreviewLoadSurface::StandaloneWindow, "/workspace/a.svg");
        assert_eq!(engine.toggle_image_info().units(), 1);
        drop(engine.accept_image_info(info("/workspace/other.svg")));
        assert!(engine.visible_image_info().is_none());
        drop(engine.accept_image_info(info("/workspace/a.svg")));
        assert_eq!(
            engine.visible_image_info().map(|info| info.byte_len),
            Some(7)
        );
        // 读过的不再读；关掉后不显示。
        assert_eq!(engine.request_image_info().units(), 0);
        drop(engine.toggle_image_info());
        assert!(engine.visible_image_info().is_none());
    }

    #[test]
    fn the_side_panel_never_reads_image_info() {
        // 信息层是窗口里按 I 打开的，开着时侧边看图也不去读文件头。
        let mut engine = engine_showing(PreviewLoadSurface::RightDockedPanel, "/workspace/a.svg");
        engine.image_info_visible = true;
        assert_eq!(engine.request_image_info().units(), 0);
    }
}
