use bennu_preview::engine::PreviewLoadSurface;
use bennu_preview::preview::PreviewSize;
use iced::Element;

use super::FileBrowser;
use crate::model::Message;
use crate::view::view_preview_window;

impl FileBrowser {
    /// `size` 是内容区大小：窗口里是顶栏下面那块，全屏时是整个屏幕。
    pub(super) fn preview_window_content(
        &self,
        size: PreviewSize,
        preview_bottom_controls_opacity: f32,
    ) -> Element<'_, Message> {
        let preview_engine = &self.preview_engine;
        view_preview_window(
            preview_engine.preview.as_ref(),
            preview_engine.text_preview_document.as_ref(),
            preview_engine.sqlite_preview.as_ref(),
            size,
            preview_engine.image_view(PreviewLoadSurface::StandaloneWindow),
            preview_engine.audio_preview.as_ref(),
            preview_engine.audio_analysis.as_ref(),
            preview_engine.video_preview.as_ref(),
            preview_engine.media_settings,
            self.user_config.file_icon_style,
            preview_bottom_controls_opacity,
            self.operation_progress_animation_frame,
            self.user_config.text_preview_view,
            bennu_preview::text_highlight::HighlightPalette::for_theme(
                &self.theme(self.main_window),
            ),
        )
    }
}
