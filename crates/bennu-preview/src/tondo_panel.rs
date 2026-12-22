//! Tondo 画的预览面板（主窗口右边停靠栏里那一格）。和 iced 版（`docked_preview_panel`）看的是同一份状态
//! （[`PreviewEngine`]），按种类一样样搬过来。见 `.trellis/tasks/12-14-tondo-preview-window/design.md` 第 2 步。
//!
//! 预览要宿主给的东西（图标的缓存、往状态机交消息）经 [`PreviewHost`] 拿：主窗口、以后的文件选择门户各自实现。

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use bennu_localization::tr;
use bennu_theme::file_icons::FileIconStyle;
use bennu_theme::icons::IconSymbol;
use bennu_ui_types::image::Handle as ImageHandle;
use bennu_ui_types::mouse::ScrollDelta;
use file_core::FileKind;
use tondo_ui::keyboard::{Key, KeyInput};
use tondo_ui::markdown::Document as MarkdownDocument;
use tondo_ui::prelude::FontWeight;
use tondo_ui::{
    button, column, container, delayed, fill, fitted, gestures, hover_overlay, icon, icon_button,
    image, layers, paragraph, progress_ring, row, scroll, shortcuts, space, text, tooltip,
    zoom_image, Align, Corner, Edges, Element, KeyAction, TextSize, Tone, Wheel,
};

use crate::animated_image_preview::AnimatedImagePreview;
use crate::audio_track_text::fact_line;
use crate::delimited_table::DelimitedTable;
use crate::document_preview::PagedDocumentPreview;
use crate::engine::{PreviewEngine, PreviewLoadSurface};
use crate::entry_icons::{path_entry_icon, EntryIcon};
use crate::font_preview::FontPreview;
use crate::font_preview_panel::{style_facts, technical_facts};
use crate::formatting::format_file_size;
use crate::image_info_text::image_info_rows;
use crate::image_preview_viewport::PreviewImageViewportMessage;
use crate::preview::image_preview_size;
use crate::preview::{FileFacts, ImagePreviewContent, PreviewContent, PreviewSize, PreviewState};
use crate::preview_message::{ImageStep, PreviewMessage};
use crate::preview_panel::tool_required_explanation;
use crate::preview_reveal::LOADING_HINT_DELAY;
use crate::text_document::{FindEvent, SearchDirection, TextPreviewDocument, TextViewerEvent};
use crate::text_view::TextViewSettings;
use crate::tondo_document_view::document_view;
use crate::tondo_find_bar::{document_find_bar, find_bar};
use crate::tondo_media::{audio_dock, audio_window, info_card, video_dock, video_window};
use crate::tondo_sqlite::{sqlite_tables, sqlite_window};
use crate::tondo_text_viewer::match_color;
use crate::tondo_text_viewer::text_viewer;
use crate::tondo_tree::{archive_tree, folder_tree};
use crate::zoom_tiles::ZoomDetail;

/// 预览嵌在哪个应用里：它的状态从这里读，用户的动作从这里交回。
pub trait PreviewHost: Sized + 'static {
    fn preview_engine(&self) -> &PreviewEngine;
    fn dispatch_preview(&mut self, message: PreviewMessage);
    fn file_icon_style(&self) -> FileIconStyle;
    /// 文件类型的图标（宿主缓存着解析好的图）。
    fn entry_icon(&self, icon: EntryIcon, side: f32) -> Element<Self>;
    fn symbol(&self, symbol: IconSymbol) -> tondo_ui::Icon;
    /// 预览里的一张图（解码进程交回的像素、缩略图缓存里的文件）换成 Tondo 的。还没换好时没有，换好了
    /// 宿主重画。
    fn picture(&self, handle: &ImageHandle) -> Option<tondo_ui::Image>;
    /// 停靠栏那一格、预览窗口的内容排出来多大（逻辑像素）：缩放、拖动按它算整张放进来多大、能拖多远。
    fn preview_panel_sized(&mut self, surface: PreviewLoadSurface, size: PreviewSize);
    /// 文本的字号、换行（主程序的设置）。
    fn text_view(&self) -> TextViewSettings;
    /// 界面是不是深色的：字体样张有深浅两张，挑和底色配的那张。
    fn dark_theme(&self) -> bool {
        false
    }
}

const ICON_EDGE: f32 = 64.0;
const ALERT_EDGE: f32 = 32.0;
const SPINNER_EDGE: f32 = 28.0;
/// 说明折行的最大宽度：太宽的一行读起来累。
const MAX_TEXT_WIDTH: f32 = 420.0;
const GAP: f32 = 8.0;
/// 字体样张四周留的边：和 iced 版一样。
const FONT_PADDING: f32 = 16.0;
/// 内容到了从底色淡入：和「加载中」同一种淡法，只是不等。
const ARRIVE_AT_ONCE: Duration = Duration::ZERO;
/// 图片都认成同一份内容：一张接一张看时直接换，不每张从底色淡入一次（和 iced 版一样）。
/// 预览窗口里图片下面那条缩放条：外面留多少、里面留多少、百分比那格多宽（和 iced 版一样）。
const ZOOM_BAR_MARGIN: f32 = 16.0;
const ZOOM_BAR_PADDING: f32 = 6.0;
const ZOOM_PERCENT_WIDTH: f32 = 52.0;
/// 百分比和 100% 差这么多以内算 1:1（缩放倍率是浮点连乘出来的）。
const ACTUAL_SIZE_TOLERANCE_PERCENT: f32 = 0.5;
const IMAGE_KEY: (&str, std::path::PathBuf) = ("image", std::path::PathBuf::new());

/// 正在显示的是哪个文件：压缩包、字体、SQLite 这些内容自己不带路径，宿主打开预览前把路径写进
/// `preview_shown_path`（主窗口在 `right_preview_panel` 里写）。停靠栏有内容时它一定在。
fn shown_path(engine: &PreviewEngine) -> std::path::PathBuf {
    engine
        .preview_shown_path
        .clone()
        .expect("停靠栏有内容时，宿主已经记下显示的是哪个文件")
}

/// 停靠栏里的预览。
pub fn docked_preview<H: PreviewHost>(host: &H) -> Element<H> {
    preview_content(host, PreviewLoadSurface::RightDockedPanel)
}

/// 预览窗口顶栏下面那块：和停靠栏同一套画法，图片的缩放、拖动按窗口那一份算。
pub fn window_preview<H: PreviewHost>(host: &H) -> Element<H> {
    preview_content(host, PreviewLoadSurface::StandaloneWindow)
}

fn preview_content<H: PreviewHost>(host: &H, surface: PreviewLoadSurface) -> Element<H> {
    let engine = host.preview_engine();
    let Some(preview) = engine.preview.as_ref() else {
        return space(fill(), fill()).into();
    };
    // 每换一个文件、每换一种画法是一份新的内容：按这两样认，换了就重新淡入。
    let (key, body): (_, Element<H>) = match preview {
        // 连着看图时上一张垫着，新图到了才换（不闪「加载中」）。
        PreviewState::Loading(_) => match engine.image_view(surface).loading_backdrop {
            Some(backdrop) => (IMAGE_KEY, image_media(host, surface, backdrop)),
            None => {
                return delayed(
                    centered(waiting(tr!("Loading preview..."))),
                    LOADING_HINT_DELAY,
                )
                .into();
            }
        },
        PreviewState::DownloadingRemoteFile(download) => (
            ("downloading", download.source_path.clone()),
            centered(waiting(tr!("Loading preview..."))),
        ),
        PreviewState::Ready(PreviewContent::Image(content)) => (
            IMAGE_KEY,
            match surface {
                PreviewLoadSurface::RightDockedPanel => image_media(host, surface, content),
                PreviewLoadSurface::StandaloneWindow => image_window(host, content),
            },
        ),
        PreviewState::Ready(PreviewContent::Text { path, .. }) => {
            (("text", path.clone()), text_body(host, path))
        }
        PreviewState::Ready(PreviewContent::Archive {
            entries, summary, ..
        }) => (
            ("archive", shown_path(engine)),
            archive_tree(entries, summary, surface, engine.preview_size),
        ),
        PreviewState::Ready(PreviewContent::Folder(folder)) => (
            ("folder", shown_path(engine)),
            folder_tree(folder, surface, engine.preview_size),
        ),
        PreviewState::Ready(PreviewContent::AnimatedImage(preview)) => (
            ("animated", preview.path().to_path_buf()),
            animated_frames(host, preview),
        ),
        PreviewState::Ready(PreviewContent::PagedDocument(document)) => (
            ("document", shown_path(engine)),
            paged_document(host, surface, document),
        ),
        PreviewState::Ready(PreviewContent::Audio {
            path,
            details,
            cover,
            lyrics,
        }) => (
            ("audio", path.clone()),
            match surface {
                PreviewLoadSurface::RightDockedPanel => {
                    audio_dock(host, path, details, cover.as_ref())
                }
                PreviewLoadSurface::StandaloneWindow => {
                    audio_window(host, path, details, cover.as_ref(), lyrics.as_deref())
                }
            },
        ),
        PreviewState::Ready(PreviewContent::Video {
            path,
            details,
            frame,
        }) => (
            ("video", path.clone()),
            match surface {
                PreviewLoadSurface::RightDockedPanel => {
                    video_dock(host, path, details, frame.as_ref())
                }
                PreviewLoadSurface::StandaloneWindow => {
                    video_window(host, path, details, frame.as_ref())
                }
            },
        ),
        PreviewState::Ready(PreviewContent::Sqlite(database)) => (
            ("sqlite", shown_path(engine)),
            match surface {
                PreviewLoadSurface::RightDockedPanel => sqlite_tables(host, database),
                PreviewLoadSurface::StandaloneWindow => sqlite_window(host, database),
            },
        ),
        PreviewState::Ready(PreviewContent::Font(font)) => {
            (("font", shown_path(engine)), font_specimen(host, font))
        }
        PreviewState::Ready(PreviewContent::FileFacts(facts)) => (
            ("facts", facts.path.clone()),
            centered(file_facts(host, facts)),
        ),
        PreviewState::Ready(PreviewContent::ToolRequired { path, tool }) => {
            let copy = tool.install_command().map(|_| {
                let tool = *tool;
                button(tr!("Copy Command"))
                    .on_press(move |host: &mut H| {
                        host.dispatch_preview(PreviewMessage::CopyToolInstallCommand(tool))
                    })
                    .into()
            });
            (
                ("tool", path.clone()),
                centered(trouble(host, tool_required_explanation(*tool), copy)),
            )
        }
        PreviewState::ImageError { path, error } => {
            let retry_path = path.clone();
            let retry = button(tr!("Retry"))
                .on_press(move |host: &mut H| {
                    host.dispatch_preview(PreviewMessage::RetryImagePreview(retry_path.clone()))
                })
                .into();
            (
                ("image-error", path.clone()),
                centered(trouble(host, error.clone(), Some(retry))),
            )
        }
        PreviewState::Error(error) => (
            ("error", shown_path(engine)),
            centered(trouble(host, error.clone(), None)),
        ),
    };
    Element::from(delayed(body, ARRIVE_AT_ONCE)).key(key)
}

/// 一张图：整张放进面板正中（小图也放大，和 iced 版一样），能滚轮缩放、拖着看、双击 1:1 和回到整张。透明的
/// 垫棋盘格。原图还没换成 Tondo 的图时先画占位的那张（屏幕大小的原图几十 MB，换要一会儿）；不两张叠着画：两张
/// 半透明叠在一起边缘会变深。
fn image_media<H: PreviewHost>(
    host: &H,
    surface: PreviewLoadSurface,
    content: &ImagePreviewContent,
) -> Element<H> {
    let viewport = host.preview_engine().image_viewports.of(surface);
    let (picture, checkered, original) = match content {
        ImagePreviewContent::Thumbnail { handle, .. } => (host.picture(handle), false, None),
        ImagePreviewContent::OriginalRaster {
            raster_handle,
            placeholder_handle,
            has_alpha,
            width,
            ..
        } => (
            host.picture(raster_handle)
                .or_else(|| host.picture(placeholder_handle)),
            *has_alpha,
            Some(*width),
        ),
        ImagePreviewContent::OriginalSvg { base_handle, .. } => {
            (host.picture(base_handle), true, None)
        }
    };
    let (width, height) = content.dimensions();
    let mut media = zoom_image(picture, width as f32, height as f32);
    // 放大后盖在上面的细节（超大图读进来的块、SVG 看得见那块的渲染）：只有拿着会话的那个面有。
    let detail = host.preview_engine().image_view(surface).zoom_detail;
    let pieces = match (detail, content) {
        (ZoomDetail::Tiles(tiles), _) => tiles.pieces(),
        (ZoomDetail::Svg(detail), ImagePreviewContent::OriginalSvg { info, .. }) => {
            vec![(detail.handle(), detail.area((info.width, info.height)))]
        }
        _ => Vec::new(),
    };
    for (handle, area) in pieces {
        if let Some(piece) = host.picture(handle) {
            media = media.piece(piece, area);
        }
    }
    let media = media
        .zoom(viewport.scale, viewport.offset.x, viewport.offset.y)
        .instant(viewport.panning)
        .pixels_beyond(original)
        .checkered(checkered);
    let send = move |message: PreviewImageViewportMessage| {
        move |host: &mut H| {
            host.dispatch_preview(PreviewMessage::PreviewImageViewport(surface, message))
        }
    };
    let at = |x: f32, y: f32| bennu_ui_types::Point::new(x, y);
    let keys = gestures(media)
        .on_press(move |host: &mut H, x, y| {
            send(PreviewImageViewportMessage::PanStarted(at(x, y)))(host)
        })
        .on_drag(move |host: &mut H, x, y| {
            send(PreviewImageViewportMessage::PointerMoved(at(x, y)))(host)
        })
        .on_release(send(PreviewImageViewportMessage::PanEnded))
        .on_leave(send(PreviewImageViewportMessage::PointerLeft))
        .on_double_click(move |host: &mut H, x, y| {
            send(PreviewImageViewportMessage::DoubleClicked(at(x, y)))(host)
        })
        .on_wheel(move |host: &mut H, wheel, x, y| {
            let delta = match wheel {
                Wheel::Steps(steps) => ScrollDelta::Lines { x: 0.0, y: steps },
                Wheel::Distance(distance) => ScrollDelta::Pixels {
                    x: 0.0,
                    y: distance,
                },
            };
            send(PreviewImageViewportMessage::Zoomed(delta, at(x, y)))(host)
        })
        .on_size(move |host: &mut H, width, height| {
            host.preview_panel_sized(surface, PreviewSize { width, height })
        })
        .on_key(move |input| {
            let message = image_key(surface, input)?;
            Some(Box::new(move |host: &mut H| host.dispatch_preview(message)) as KeyAction<H>)
        });
    Element::from(keys).keyboard_target()
}

/// 预览窗口里的图：黑底（照 Apple 的照片、预览），I 打开的信息层在左上角；指针一动底部浮出缩放条（缩小、百分比、
/// 放大、1:1 和整张来回切、信息），停一会儿淡掉。和 iced 版一样，缩略图（原图还没读好）没有缩放条。
fn image_window<H: PreviewHost>(host: &H, content: &ImagePreviewContent) -> Element<H> {
    let engine = host.preview_engine();
    let view = engine.image_view(PreviewLoadSurface::StandaloneWindow);
    let media = container(image_media(
        host,
        PreviewLoadSurface::StandaloneWindow,
        content,
    ))
    .background(Tone::Backstage)
    .width(fill())
    .height(fill());
    let mut stack: Vec<Element<H>> = vec![media.into()];
    if let Some(info) = view.info {
        stack.push(info_card(image_info_rows(content, info)));
    }
    let shown = layers(stack).width(fill()).height(fill());
    let percent = match content {
        ImagePreviewContent::Thumbnail { .. } => return shown.into(),
        ImagePreviewContent::OriginalRaster { .. } | ImagePreviewContent::OriginalSvg { .. } => {
            let (width, height) = content.dimensions();
            let (fit_width, fit_height) = image_preview_size(engine.preview_size, width, height);
            view.viewport.zoom_percent(
                width,
                bennu_ui_types::Size::new(fit_width, fit_height),
                view.display_scale,
            )
        }
    };
    let bar = container(
        container(zoom_bar(host, percent, view.info.is_some()))
            .padding(ZOOM_BAR_PADDING)
            .background(Tone::Popover)
            .corner(Corner::Popover),
    )
    .padding(ZOOM_BAR_MARGIN)
    .align_x(Align::Center)
    .width(fill());
    hover_overlay(shown, bar).into()
}

/// 缩小、百分比、放大，1:1 和整张来回切（在 1:1 时回到整张），信息层开关。
fn zoom_bar<H: PreviewHost>(host: &H, percent: f32, info_shown: bool) -> Element<H> {
    let viewport = |message: PreviewImageViewportMessage| {
        move |host: &mut H| {
            host.dispatch_preview(PreviewMessage::PreviewImageViewport(
                PreviewLoadSurface::StandaloneWindow,
                message,
            ))
        }
    };
    let at_actual_size = (percent - 100.0).abs() <= ACTUAL_SIZE_TOLERANCE_PERCENT;
    let toggle: Element<H> = if at_actual_size {
        icon_button(host.symbol(IconSymbol::Maximize))
            .on_press(viewport(PreviewImageViewportMessage::FitOrActualToggled))
            .into()
    } else {
        button("1:1")
            .on_press(viewport(PreviewImageViewportMessage::FitOrActualToggled))
            .into()
    };
    row![
        icon_button(host.symbol(IconSymbol::ZoomOut))
            .on_press(viewport(PreviewImageViewportMessage::ZoomedOut)),
        container(text(format!("{percent:.0}%")).tone(Tone::Muted))
            .width(ZOOM_PERCENT_WIDTH)
            .align_x(Align::Center),
        icon_button(host.symbol(IconSymbol::ZoomIn))
            .on_press(viewport(PreviewImageViewportMessage::ZoomedIn)),
        space(4.0, 0.0),
        toggle,
        tooltip(
            icon_button(host.symbol(IconSymbol::Info))
                .toggled(info_shown)
                .on_press(|host: &mut H| host.dispatch_preview(PreviewMessage::ImageInfoToggled)),
            tr!("Info"),
        ),
    ]
    .gap(2.0)
    .align(Align::Center)
    .into()
}

/// 点过图片以后按的键：+/-/0/1 缩放、整张、1:1，←/→ 上一张、下一张，窗口里 I 开关信息层；带 Ctrl、Alt、Super 的
/// 不管。和 iced 版的 `docked_image_keys` 一样，侧边没有信息层，I 不接——不然在侧边按 I 会悄悄改掉窗口的开关。
fn image_key(surface: PreviewLoadSurface, input: &KeyInput) -> Option<PreviewMessage> {
    let modifiers = input.modifiers;
    if modifiers.ctrl || modifiers.alt || modifiers.logo {
        return None;
    }
    let viewport = match (input.key, input.text.as_deref()) {
        (Key::Left, _) => return Some(PreviewMessage::ImageStepRequested(ImageStep::Previous)),
        (Key::Right, _) => return Some(PreviewMessage::ImageStepRequested(ImageStep::Next)),
        (_, Some("i" | "I")) if surface == PreviewLoadSurface::StandaloneWindow => {
            return Some(PreviewMessage::ImageInfoToggled)
        }
        (_, Some("+" | "=")) => PreviewImageViewportMessage::ZoomedIn,
        (_, Some("-")) => PreviewImageViewportMessage::ZoomedOut,
        (_, Some("0")) => PreviewImageViewportMessage::FitRequested,
        (_, Some("1")) => PreviewImageViewportMessage::ActualSizeRequested,
        _ => return None,
    };
    Some(PreviewMessage::PreviewImageViewport(surface, viewport))
}

/// 文本：原文用 Tondo 的查看器，Markdown 画成排好的文章，CSV 画成表。文档还没开好时说一声。
fn text_body<H: PreviewHost>(host: &H, path: &Path) -> Element<H> {
    let document = host
        .preview_engine()
        .text_preview_document
        .as_ref()
        .filter(|document| document.path() == path);
    match document {
        None => centered(caption(tr!("Text preview is not ready"))),
        Some(document) if document.shows_rendered_markdown() => match document.markdown_shared() {
            Some(markdown) => rendered_markdown(host, document, markdown),
            None => centered(named(host, path)),
        },
        Some(document) if document.shows_table() => match document.table() {
            Some(table) => delimited_table(table),
            None => centered(named(host, path)),
        },
        Some(document) => {
            // 搜索条、跳行条在文字上方；读不下去时下面一行说明。
            let bar = find_bar(host, document);
            let viewer = text_viewer(path.to_path_buf(), host.text_view()).find_open(bar.is_some());
            let mut parts: Vec<Element<H>> = bar.into_iter().collect();
            parts.push(Element::from(viewer).keyboard_target());
            if let Some(error) = document.read_error() {
                parts.push(caption(tr!("Could not load more text preview: %1", error)));
            }
            column(parts).into()
        }
    }
}

/// 渲染好的 Markdown：搜索条在上面，下面一篇可以滚、可以选字复制。和 iced 版一样，焦点在文章里时 Esc 关搜索条，
/// F3 / Shift+F3、Ctrl+F 是查找。
fn rendered_markdown<H: PreviewHost>(
    host: &H,
    document: &TextPreviewDocument,
    markdown: Arc<MarkdownDocument>,
) -> Element<H> {
    let bar = find_bar(host, document);
    let bar_open = bar.is_some();
    let article: Element<H> = if markdown.blocks().is_empty() {
        centered(caption(tr!("(empty file)")))
    } else {
        let article = match document.rendered_search() {
            Some((matches, current)) => tondo_ui::marked_markdown(
                markdown,
                tondo_ui::markdown::Marks {
                    all: Arc::clone(matches),
                    current,
                    tint: match_color,
                },
            ),
            None => tondo_ui::markdown(markdown),
        };
        let page = article.keyboard_target();
        scroll(container(page).padding(Edges::symmetric(12.0, 16.0))).into()
    };
    let keys = move |input: &KeyInput| {
        let shift = input.modifiers.shift;
        let ctrl_f = input.modifiers.ctrl
            && input
                .text
                .as_deref()
                .is_some_and(|text| text.eq_ignore_ascii_case("f"));
        let event = match input.key {
            Key::Escape if bar_open => FindEvent::Close,
            Key::Function(3) if shift => FindEvent::Step(SearchDirection::Backward),
            Key::Function(3) => FindEvent::Step(SearchDirection::Forward),
            _ if ctrl_f => FindEvent::OpenSearch { seed: None },
            _ => return None,
        };
        let message = PreviewMessage::TextViewer(TextViewerEvent::Find(event));
        Some(Box::new(move |host: &mut H| host.dispatch_preview(message)) as KeyAction<H>)
    };
    let mut parts: Vec<Element<H>> = bar.into_iter().collect();
    parts.push(shortcuts(article, keys).into());
    if let Some(error) = document.read_error() {
        parts.push(caption(tr!("Could not load more text preview: %1", error)));
    }
    column(parts).into()
}

/// CSV、TSV 渲染成表：表头加粗，表自己横着滚，整块竖着滚；只读了前面一部分时下面一行说明。
fn delimited_table<H: PreviewHost>(table: &DelimitedTable) -> Element<H> {
    let header = table
        .columns
        .iter()
        .map(|name| text(name.clone()).weight(FontWeight::Semibold).into())
        .collect();
    let rows = table
        .rows
        .iter()
        .map(|row| row.iter().map(|cell| text(cell.clone()).into()).collect())
        .collect();
    let mut parts: Vec<Element<H>> = vec![tondo_ui::table(header, rows).into()];
    if table.truncated {
        parts.push(caption(tr!(
            "Only the first %1 rows are shown.",
            table.rows.len()
        )));
    }
    scroll(
        container(column(parts).gap(GAP).align(Align::Start)).padding(Edges::symmetric(12.0, 16.0)),
    )
    .into()
}

/// 分页文档：搜索开着时搜索条在上面，下面是能滚的页。停靠栏里和 iced 版一样没有缩放、页码浮条（键盘照旧）。
fn paged_document<H: PreviewHost>(
    host: &H,
    surface: PreviewLoadSurface,
    document: &PagedDocumentPreview,
) -> Element<H> {
    let mut parts: Vec<Element<H>> = document_find_bar(host, document).into_iter().collect();
    parts.push(Element::from(document_view(surface)).keyboard_target());
    column(parts).into()
}

/// 动图：当前帧叠在上一帧上（新帧的像素还没换成 Tondo 的图时露着上一帧，换帧不闪），等比放进面板、正中。
/// 帧由状态机按时间换。
fn animated_frames<H: PreviewHost>(host: &H, preview: &AnimatedImagePreview) -> Element<H> {
    let previous = preview
        .previous_frame_handle()
        .and_then(|handle| host.picture(handle));
    let current = host.picture(preview.current_frame_handle());
    let frames = previous
        .into_iter()
        .chain(current)
        .map(|frame| image(frame).width(fill()).height(fill()).into())
        .collect();
    fitted(
        layers(frames),
        preview.width() as f32,
        preview.height() as f32,
    )
    .into()
}

/// 字体：族名、两行事实（档名和全名；轮廓、字形数、版本），下面是解码进程用这个字体排的样张，按面板宽缩小。
/// 样张换成 Tondo 的图之前先空着。
fn font_specimen<H: PreviewHost>(host: &H, font: &FontPreview) -> Element<H> {
    let specimen = match host.dark_theme() {
        true => &font.for_dark_theme,
        false => &font.for_light_theme,
    };
    let mut parts: Vec<Element<H>> = vec![paragraph(font.facts.family.clone())
        .size(TextSize::Title)
        .into()];
    for facts in [style_facts(&font.facts), technical_facts(&font.facts)] {
        if !facts.is_empty() {
            parts.push(paragraph(fact_line(facts)).tone(Tone::Muted).into());
        }
    }
    if let Some(picture) = host.picture(specimen) {
        let (width, height) = (picture.width() as f32, picture.height() as f32);
        parts.push(fitted(image(picture), width, height).into());
    }
    scroll(
        column(parts)
            .gap(GAP)
            .padding(Edges::all(FONT_PADDING))
            .width(fill()),
    )
    .into()
}

/// 在等、说不准多久：转圈加一行灰字。
fn waiting<H: PreviewHost>(label: String) -> Element<H> {
    column![
        progress_ring(None).size(SPINNER_EDGE),
        text(label).tone(Tone::Muted),
    ]
    .gap(12.0)
    .align(Align::Center)
    .into()
}

/// 没有内容可预览：类型图标、名字、一行「类型 · 大小」。不是错误，不画警告。
fn file_facts<H: PreviewHost>(host: &H, facts: &FileFacts) -> Element<H> {
    let details = fact_line(
        facts
            .type_name
            .iter()
            .cloned()
            .chain(facts.size.map(format_file_size)),
    );
    let mut lines = name_lines(host, &facts.path, facts.kind);
    lines.push(caption(details));
    stacked(lines)
}

/// 渲染不出来的文本：只画图标和名字。
fn named<H: PreviewHost>(host: &H, path: &Path) -> Element<H> {
    stacked(name_lines(host, path, FileKind::File))
}

fn name_lines<H: PreviewHost>(host: &H, path: &Path, kind: FileKind) -> Vec<Element<H>> {
    let name = path.file_name().unwrap_or(path.as_os_str());
    let icon = path_entry_icon(host.file_icon_style(), kind, path);
    vec![
        host.entry_icon(icon, ICON_EDGE),
        paragraph(name.to_string_lossy().into_owned())
            .size(TextSize::Title)
            .align(Align::Center)
            .into(),
    ]
}

/// 出了问题、缺了东西：警示图标、灰的说明，有能做的事时下面一个按钮。
fn trouble<H: PreviewHost>(host: &H, message: String, action: Option<Element<H>>) -> Element<H> {
    let mut lines = vec![
        icon(host.symbol(IconSymbol::TriangleAlert))
            .size(ALERT_EDGE)
            .tone(Tone::Muted)
            .into(),
        caption(message),
    ];
    lines.extend(action);
    column(lines).gap(12.0).align(Align::Center).into()
}

fn caption<H: PreviewHost>(line: String) -> Element<H> {
    paragraph(line)
        .tone(Tone::Muted)
        .align(Align::Center)
        .into()
}

fn stacked<H: PreviewHost>(lines: Vec<Element<H>>) -> Element<H> {
    column(lines).gap(GAP).align(Align::Center).into()
}

/// 在给的地方正中，最宽 [`MAX_TEXT_WIDTH`]（比它窄的内容在这一栏里也正中）。
fn centered<H: PreviewHost>(content: Element<H>) -> Element<H> {
    container(
        container(content)
            .width(MAX_TEXT_WIDTH)
            .align_x(Align::Center),
    )
    .center()
    .width(fill())
    .height(fill())
    .into()
}

#[cfg(test)]
#[path = "tondo_panel_tests.rs"]
mod tests;
