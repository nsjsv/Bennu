//! 预览：按空格的预览窗口、主窗口停靠栏里那一格、文件选择窗的预览都是它。状态机在 [`engine`]，画法在
//! [`tondo_panel`]；宿主（主程序、文件选择门户）拿着状态机，经 [`tondo_panel::PreviewHost`] 接上。

pub mod animated_image_preview;
pub mod article_links;
pub mod article_pictures;
pub(crate) mod audio_preview;
mod audio_preview_panel;
mod audio_timeline;
mod audio_track_text;
pub mod commands;
/// CSV、TSV 的表格：打开时后台切一次开头一段，文档里留着。
pub(crate) mod delimited_table;
pub mod document_preview;
pub mod engine;
/// 目录里的一项用哪个图标。
pub mod entry_icons;
/// 文件夹样式（颜色、小图标）、标签圆点的画法：主程序与选择窗共用。
pub mod folder_looks;
pub mod folder_preview;
pub(crate) mod font_preview;
mod font_preview_panel;
pub mod formatting;
mod image_info_text;
pub mod image_preview_viewport;
pub mod info_overlay;
pub(crate) mod media_controls;
/// 属性窗口的「详细信息」：按种类读一次，文案和信息层共用。
pub mod media_details;
pub mod original_image_preview;
pub(crate) mod panel_text;
pub mod picture;
pub mod preview;
pub mod preview_config;
pub mod preview_loading;
pub mod preview_message;
pub(crate) mod preview_panel;
mod preview_reveal;
pub(crate) mod remote_preview_cache;
mod row_position;
mod scroll_bars;
pub(crate) mod sqlite_preview;
pub(crate) mod subscription;
pub mod svg_fonts;
pub mod system_icon;
pub mod tag_looks;
pub mod task;
pub mod text_document;
/// 就地改一篇文本：读出整篇、存回去。
pub mod text_editing;
pub mod text_find_bar;
pub mod text_preview;
pub(crate) mod text_preview_loading;
pub mod text_preview_viewer;
mod text_status_bar;
pub mod text_view;
mod tondo_animated;
mod tondo_audio;
mod tondo_audio_timeline;
mod tondo_document_view;
pub mod tondo_find_bar;
mod tondo_lyrics;
mod tondo_media;
mod tondo_page_bar;
pub mod tondo_panel;
mod tondo_scrub;
mod tondo_sqlite;
mod tondo_text_bar;
mod tondo_text_viewer;
mod tondo_tree;
mod tondo_video;
mod type_words;
pub mod unreadable;
pub mod video_preview;
pub(crate) mod video_preview_panel;
pub(crate) mod video_surface;
mod video_track_text;
pub mod web_download;
pub mod window_shell;
pub(crate) mod zoom_tiles;
