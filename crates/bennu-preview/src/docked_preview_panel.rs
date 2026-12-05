//! 右侧停靠区的预览面板：和空格窗口看的是同一份内容，版式是窄栏自己的——底色就是面板色，
//! 画面上不盖东西，音视频的控件在画面下面，窗口才有的东西（缩放浮条、信息层、状态栏、
//! SQL 查询、波形、歌词）不画。四周留白和尺寸估算归宿主（`PreviewSize` 已经扣掉了留白）。

use iced::widget::Space;
use iced::Element;

use crate::animated_image_preview_panel::animated_frames;
use crate::docked_media_panel::{docked_audio_panel, docked_video_panel};
use crate::document_preview_panel::docked_document_panel;
use crate::engine::SqlitePreviewState;
use crate::file_facts_panel::file_facts_panel;
use crate::font_preview_panel::font_preview_panel;
use crate::image_preview_panel::docked_image_panel;
use crate::loading_hint::loading_hint;
use crate::operation_progress::remote_preview_download_panel;
use crate::preview::{
    AudioPreviewPlayback, ImageView, PreviewContent, PreviewSize, PreviewState,
    VideoPreviewPlayback,
};
use crate::preview_config::MediaPlaybackSettings;
use crate::preview_message::PreviewMessage;
use crate::preview_panel::{image_error_panel, preview_error_panel, tool_required_panel};
use crate::preview_reveal::{preview_reveal, RevealPhase};
use crate::preview_tree_panel::archive_preview_panel;
use crate::scroll_wiring::ScrollRegionWiring;
use crate::sqlite_preview_panel::tables_tab;
use crate::text_highlight::HighlightPalette;
use crate::text_preview::TextPreviewDocument;
use crate::text_preview_panel::docked_text_panel;
use crate::text_view::TextViewSettings;
use bennu_theme::file_icons::FileIconStyle;

// 参数集合是共享预览状态到视图的完整投影，和窗口入口一样平铺
#[allow(clippy::too_many_arguments)]
pub fn view_docked_preview<'a, Message>(
    preview: &'a PreviewState,
    text_preview_document: Option<&'a TextPreviewDocument>,
    sqlite_preview_state: Option<&'a SqlitePreviewState>,
    size: PreviewSize,
    image_view: ImageView<'a>,
    audio_preview: Option<&'a AudioPreviewPlayback>,
    video_preview: Option<&'a VideoPreviewPlayback>,
    media_settings: MediaPlaybackSettings,
    file_icons: FileIconStyle,
    operation_progress_animation_frame: u8,
    archive_scroll: ScrollRegionWiring<'static, Message>,
    document_scroll: ScrollRegionWiring<'static, Message>,
    markdown_scroll: ScrollRegionWiring<'a, Message>,
    sqlite_tables_scroll: ScrollRegionWiring<'a, Message>,
    sqlite_data_scroll: ScrollRegionWiring<'a, Message>,
    text_view: TextViewSettings,
    text_palette: HighlightPalette,
    plain_viewer: impl Fn(&'a TextPreviewDocument, TextViewSettings) -> Element<'a, Message> + 'a,
    on_sqlite_resize_drag_finished: impl Fn() -> Message + 'static,
) -> Element<'a, Message>
where
    Message: 'static + Clone + From<PreviewMessage>,
{
    let image = |content| {
        docked_image_panel(
            content,
            size,
            image_view.viewport,
            image_view.display_scale,
            image_view.zoom_detail,
        )
    };
    let phase = RevealPhase::of(preview, &image_view);
    let panel: Element<'a, Message> = match preview {
        // 连着看图时上一张垫着，新图第一帧到了才换（不闪「加载中」）。
        PreviewState::Loading(_) => match image_view.loading_backdrop {
            Some(backdrop) => image(backdrop),
            None => loading_hint(),
        },
        PreviewState::DownloadingRemoteFile(download) => {
            remote_preview_download_panel(download, operation_progress_animation_frame).into()
        }
        PreviewState::Ready(PreviewContent::Image(content)) => image(content),
        PreviewState::Ready(PreviewContent::AnimatedImage(preview)) => {
            animated_frames(preview, size).into()
        }
        PreviewState::Ready(PreviewContent::Video {
            path,
            details,
            frame,
        }) => docked_video_panel(path, frame.as_ref(), details, video_preview, media_settings),
        PreviewState::Ready(PreviewContent::Audio {
            path,
            details,
            cover,
            ..
        }) => docked_audio_panel(path, details, cover.as_ref(), audio_preview, media_settings),
        PreviewState::Ready(PreviewContent::Text { path, .. }) => docked_text_panel(
            text_preview_document.filter(|document| document.path() == path.as_path()),
            text_view,
            text_palette,
            plain_viewer,
            markdown_scroll,
        )
        .into(),
        PreviewState::Ready(PreviewContent::Font(font)) => {
            font_preview_panel(font, text_palette, sqlite_data_scroll)
        }
        PreviewState::Ready(PreviewContent::PagedDocument(document)) => {
            docked_document_panel(document, size, document_scroll)
        }
        PreviewState::Ready(PreviewContent::Sqlite(database)) => tables_tab(
            database,
            sqlite_preview_state,
            sqlite_tables_scroll,
            sqlite_data_scroll,
            on_sqlite_resize_drag_finished,
        ),
        PreviewState::Ready(PreviewContent::Archive {
            entries,
            summary,
            viewport,
        }) => archive_preview_panel(
            entries,
            summary,
            *viewport,
            size,
            archive_scroll,
            file_icons,
        )
        .into(),
        // 面板的目标不含文件夹（宿主的 `panel_preview_target`），不会走到这里。
        PreviewState::Ready(PreviewContent::Folder(_)) => Space::new().into(),
        PreviewState::Ready(PreviewContent::FileFacts(facts)) => {
            file_facts_panel(facts, file_icons)
        }
        PreviewState::Ready(PreviewContent::ToolRequired { tool, .. }) => {
            tool_required_panel(*tool)
        }
        PreviewState::Error(error) => preview_error_panel(error.clone(), None),
        PreviewState::ImageError { path, error } => image_error_panel(path, error),
    };
    preview_reveal(phase, panel)
}
