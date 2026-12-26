//! Tondo 画的预览面板（主窗口右边停靠栏里那一格），和预览窗口顶栏下面那块。状态在 [`PreviewEngine`]。
//!
//! 预览要宿主给的东西（图标的缓存、往状态机交消息）经 [`PreviewHost`] 拿：主窗口、以后的文件选择门户各自实现。

use std::path::Path;
use std::sync::Arc;

use bennu_localization::tr;
use bennu_theme::file_icons::FileIconStyle;
use bennu_theme::icons::IconSymbol;
use bennu_ui_types::mouse::ScrollDelta;
use file_core::FileKind;
use tondo_ui::keyboard::{Key, KeyInput};
use tondo_ui::markdown::Document as MarkdownDocument;
use tondo_ui::prelude::FontWeight;
use tondo_ui::{
    awaiting, button, column, come_and_go, container, fill, fitted, gestures, hover_overlay, icon,
    icon_button, image, layers, paragraph, progress_ring, row, scroll, shortcuts, space, swap,
    text, toast, tooltip, unfold, zoom_image, Align, Container, Edges, Element, KeyAction, Swap,
    TextSize, Tone, Wheel, ZoomImage,
};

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
use crate::picture::Picture;
use crate::preview::image_preview_size;
use crate::preview::{FileFacts, ImagePreviewContent, PreviewContent, PreviewSize, PreviewState};
use crate::preview_message::{ImageStep, PreviewMessage};
use crate::preview_panel::tool_required_explanation;
use crate::preview_reveal::LOADING_HINT_DELAY;
use crate::text_document::{FindEvent, SearchDirection, TextPreviewDocument, TextViewerEvent};
use crate::text_view::{TextViewChange, TextViewSettings};
use crate::tondo_animated::{animated_frames, animated_window};
use crate::tondo_audio::{audio_dock, audio_window};
use crate::tondo_document_view::document_view;
use crate::tondo_find_bar::{document_find_bar, find_bar};
use crate::tondo_media::info_card;
use crate::tondo_page_bar::page_bar;
use crate::tondo_sqlite::{sqlite_tables, sqlite_window};
pub use crate::tondo_text_bar::RENDERED_SWITCH_HEIGHT;
use crate::tondo_text_bar::{rendered_mode_switch, status_bar};
use crate::tondo_text_viewer::match_color;
use crate::tondo_text_viewer::text_viewer;
use crate::tondo_tree::{archive_tree, folder_tree};
use crate::tondo_video::{video_dock, video_in_gallery, video_window};
use crate::zoom_tiles::ZoomDetail;

/// 预览嵌在哪个应用里：它的状态从这里读，用户的动作从这里交回。
pub trait PreviewHost: Sized + 'static {
    fn preview_engine(&self) -> &PreviewEngine;
    fn dispatch_preview(&mut self, message: PreviewMessage);
    fn file_icon_style(&self) -> FileIconStyle;
    /// 文件类型的图标（宿主缓存着解析好的图）。
    fn entry_icon(&self, icon: EntryIcon, side: f32) -> Element<Self>;
    fn symbol(&self, symbol: IconSymbol) -> tondo_ui::Icon;
    /// 缩略图缓存里的文件解好的样子。还没解好时没有，解好了宿主重画。
    fn thumbnail(&self, handle: &bennu_ui_types::image::Handle) -> Option<tondo_ui::Image>;
    /// 预览里的一张图。
    fn picture(&self, picture: &Picture) -> Option<tondo_ui::Image> {
        match picture {
            Picture::Thumbnail(handle) => self.thumbnail(handle),
            Picture::Decoded(image) => Some(image.clone()),
        }
    }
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
/// 字体样张四周留的边。
const FONT_PADDING: f32 = 16.0;
/// 预览窗口里浮在底下的条里面留多少，图片那条的百分比那格多宽。
const FLOATING_BAR_PADDING: f32 = 6.0;
const ZOOM_PERCENT_WIDTH: f32 = 52.0;
/// 百分比和 100% 差这么多以内算 1:1（缩放倍率是浮点连乘出来的）。
const ACTUAL_SIZE_TOLERANCE_PERCENT: f32 = 0.5;
/// 图片都认成同一份内容：一张接一张看时新的在底下、旧的从上面淡掉（[`image_media`]），不从底色过一下。
const IMAGE_KEY: ContentKey = ("image", std::path::PathBuf::new());

/// 哪种画法、哪个文件。
type ContentKey = (&'static str, std::path::PathBuf);

/// 正在显示的是哪个文件：压缩包、字体、SQLite 这些内容自己不带路径，宿主打开预览前把路径写进
/// `preview_shown_path`（主窗口在 `main_window_preview` 里写）。停靠栏有内容时它一定在。
fn shown_path(engine: &PreviewEngine) -> std::path::PathBuf {
    engine
        .preview_shown_path
        .clone()
        .expect("停靠栏有内容时，宿主已经记下显示的是哪个文件")
}

/// 停靠栏里的预览。
pub fn docked_preview<H: PreviewHost>(host: &H) -> Element<H> {
    preview_content(host, PreviewLoadSurface::MainWindow)
}

/// 画廊中间那张大的，和停靠栏同一套画法。`framed` 给哪个文件的画面标上它是条目大的那一份，`homed` 说明它在底下还有一份小的
/// （[`Swap::homing`]）。图马上就在、旧的从上面淡掉（两张都半透明会透出底色，闪一下），别的淡入。还在读、又没有上一张图垫着，
/// 或者只有名字、类型可写时没有：画廊自己画条目的图标，名字已经在它下面写着。
pub fn gallery_preview<H: PreviewHost>(
    host: &H,
    framed: impl FnOnce(&Path, Element<H>) -> Element<H>,
    homed: impl Fn(&Path, Swap<H>) -> Swap<H>,
) -> Option<Swap<H>> {
    let surface = PreviewLoadSurface::MainWindow;
    let engine = host.preview_engine();
    let preview = engine.preview.as_ref()?;
    let image = match preview {
        PreviewState::Loading(_) => Some(engine.image_view(surface).loading_backdrop?),
        PreviewState::Ready(PreviewContent::Image(content)) => Some(content),
        PreviewState::Ready(PreviewContent::FileFacts(_)) => return None,
        PreviewState::Ready(_)
        | PreviewState::DownloadingRemoteFile(_)
        | PreviewState::ImageError { .. }
        | PreviewState::Error(_) => None,
    };
    if let Some(content) = image {
        let path = content.path();
        let media = image_media(host, surface, content, |media| {
            homed(path, swap(framed(path, media).key(path)))
        });
        return Some(homed(path, swap(media.key(IMAGE_KEY))));
    }
    if let PreviewState::Ready(PreviewContent::Video {
        path,
        details,
        frame,
    }) = preview
    {
        let framed = |screen| framed(path, screen);
        let video = video_in_gallery(host, path, details, frame.as_ref(), framed);
        let video = swap(video.key(("video", path.clone()))).crossfading();
        return Some(homed(path, video));
    }
    let (key, content) = content_of(host, preview, surface)?;
    let content = framed(&key.1, content);
    Some(swap(content.key(key)).crossfading())
}

/// 预览窗口顶栏下面那块：和停靠栏同一套画法，图片的缩放、拖动按窗口那一份算。
pub fn window_preview<H: PreviewHost>(host: &H) -> Element<H> {
    preview_content(host, PreviewLoadSurface::StandaloneWindow)
}

fn preview_content<H: PreviewHost>(host: &H, surface: PreviewLoadSurface) -> Element<H> {
    let Some(preview) = host.preview_engine().preview.as_ref() else {
        return space(fill(), fill()).into();
    };
    match content_of(host, preview, surface) {
        Some((key, content)) => swap(content.key(key)).fading_in().into(),
        None => awaiting(
            centered(waiting(tr!("Loading preview..."))),
            LOADING_HINT_DELAY,
        )
        .into(),
    }
}

/// `preview` 画出来的样子和它的 key：每换一个文件、每换一种画法是一份新的内容，按这两样认。还在读、没有上一张图垫着时没有。
fn content_of<H: PreviewHost>(
    host: &H,
    preview: &PreviewState,
    surface: PreviewLoadSurface,
) -> Option<(ContentKey, Element<H>)> {
    let engine = host.preview_engine();
    Some(match preview {
        // 连着看图时上一张垫着，新图到了才换（不闪「加载中」）。
        PreviewState::Loading(_) => {
            let backdrop = engine.image_view(surface).loading_backdrop?;
            (IMAGE_KEY, image_media(host, surface, backdrop, swap))
        }
        PreviewState::DownloadingRemoteFile(download) => (
            ("downloading", download.source_path.clone()),
            centered(waiting(tr!("Loading preview..."))),
        ),
        PreviewState::Ready(PreviewContent::Image(content)) => (
            IMAGE_KEY,
            match surface {
                PreviewLoadSurface::MainWindow => image_media(host, surface, content, swap),
                PreviewLoadSurface::StandaloneWindow => image_window(host, content),
            },
        ),
        PreviewState::Ready(PreviewContent::Text { path, .. }) => (
            ("text", path.clone()),
            match surface {
                PreviewLoadSurface::MainWindow => text_body(host, path, surface),
                PreviewLoadSurface::StandaloneWindow => text_window(host, path),
            },
        ),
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
            match surface {
                PreviewLoadSurface::MainWindow => animated_frames(host, preview),
                PreviewLoadSurface::StandaloneWindow => animated_window(host, preview),
            },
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
                PreviewLoadSurface::MainWindow => audio_dock(host, path, details, cover.as_ref()),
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
                PreviewLoadSurface::MainWindow => video_dock(host, path, details, frame.as_ref()),
                PreviewLoadSurface::StandaloneWindow => {
                    video_window(host, path, details, frame.as_ref())
                }
            },
        ),
        PreviewState::Ready(PreviewContent::Sqlite(database)) => (
            ("sqlite", shown_path(engine)),
            match surface {
                PreviewLoadSurface::MainWindow => sqlite_tables(host, database),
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
    })
}

/// 停靠栏里没有可预览的：写一句 `hint`，和预览内容之间同样淡入淡出。
pub fn no_preview<H: PreviewHost>(hint: String) -> Element<H> {
    let hint = centered(text(hint).tone(Tone::Muted).into());
    swap(hint.key("no-preview")).fading_in().into()
}

/// 看过的一张图 `content`，会话已经不在这里了，按下它是 `pressed`：和 [`gallery_preview`] 画它时是同一个控件、同一个 key，
/// 交出去、拿回来都接着画，不闪。
pub fn kept_image<H: PreviewHost>(
    host: &H,
    content: &ImagePreviewContent,
    framed: impl FnOnce(&Path, Element<H>) -> Element<H>,
    homed: impl Fn(&Path, Swap<H>) -> Swap<H>,
    pressed: impl Fn(&mut H) + 'static,
) -> Swap<H> {
    let path = content.path();
    let image = framed(path, fitted_image(host, content).into()).key(path);
    let image = gestures(homed(path, swap(image)));
    let image = image.on_press(move |host: &mut H, _, _| pressed(host));
    homed(
        path,
        swap(Element::from(image).keyboard_target().key(IMAGE_KEY)),
    )
}

/// `content` 整张放进给它的地方。原图还没换成 Tondo 的图时先画占位的那张（屏幕大小的原图几十 MB，换要一会儿）；不两张
/// 叠着画：两张半透明叠在一起边缘会变深。
fn fitted_image<H: PreviewHost>(host: &H, content: &ImagePreviewContent) -> ZoomImage {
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
    zoom_image(picture, width as f32, height as f32)
        .pixels_beyond(original)
        .checkered(checkered)
}

/// 一张图：整张放进面板正中（小图也放大），能滚轮缩放、拖着看、双击 1:1 和回到整张。透明的
/// 垫棋盘格。换了一张时怎么换由 `shown` 定：[`swap`] 是新的马上就在，旧的盖在上面淡掉。
fn image_media<H: PreviewHost>(
    host: &H,
    surface: PreviewLoadSurface,
    content: &ImagePreviewContent,
    shown: impl FnOnce(Element<H>) -> Swap<H>,
) -> Element<H> {
    let viewport = host.preview_engine().image_viewports.of(surface);
    let mut media = fitted_image(host, content);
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
        .instant(viewport.panning);
    let send = move |message: PreviewImageViewportMessage| {
        move |host: &mut H| {
            host.dispatch_preview(PreviewMessage::PreviewImageViewport(surface, message))
        }
    };
    let at = |x: f32, y: f32| bennu_ui_types::Point::new(x, y);
    let keys = gestures(shown(Element::from(media).key(content.path())))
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

/// 预览窗口里的图：黑底，I 打开的信息层在左上角；指针一动底部浮出缩放条（缩小、百分比、
/// 放大、1:1 和整张来回切、信息），停一会儿淡掉。缩略图（原图还没读好）没有缩放条。
fn image_window<H: PreviewHost>(host: &H, content: &ImagePreviewContent) -> Element<H> {
    let engine = host.preview_engine();
    let view = engine.image_view(PreviewLoadSurface::StandaloneWindow);
    let media = container(image_media(
        host,
        PreviewLoadSurface::StandaloneWindow,
        content,
        swap,
    ))
    .background(Tone::Backstage)
    .width(fill())
    .height(fill());
    let info = view.info;
    let info = info.map(|info| info_card(image_info_rows(content, info)));
    let shown = layers(vec![media.into(), come_and_go(info).into()])
        .width(fill())
        .height(fill());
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
    hover_overlay(
        shown,
        floating_bar(zoom_bar(host, percent, view.info.is_some())),
    )
    .into()
}

/// 预览窗口里浮在内容底下的条：缩放、页码、播放。底是 [`hover_overlay`] 的毛玻璃，底下什么颜色都可能，条上的字都用
/// 正文色（[`tondo_ui::Palette::bar_tint`]）。
pub(crate) fn floating_bar<H: PreviewHost>(content: impl Into<Element<H>>) -> Container<H> {
    container(content).padding(FLOATING_BAR_PADDING)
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
        container(text(format!("{percent:.0}%")))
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
/// 不管。侧边没有信息层，I 不接——不然在侧边按 I 会悄悄改掉窗口的开关。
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

/// 正在看的文本文件的文档；还没开好时没有。
fn text_document<'a, H: PreviewHost>(host: &'a H, path: &Path) -> Option<&'a TextPreviewDocument> {
    host.preview_engine()
        .text_preview_document
        .as_ref()
        .filter(|document| document.path() == path)
}

/// 预览窗口里的文本：上面切换渲染和原文，下面一条状态栏。
fn text_window<H: PreviewHost>(host: &H, path: &Path) -> Element<H> {
    let body = text_body(host, path, PreviewLoadSurface::StandaloneWindow);
    let Some(document) = text_document(host, path) else {
        return body;
    };
    let mut parts: Vec<Element<H>> = rendered_mode_switch(document).into_iter().collect();
    parts.push(container(body).width(fill()).height(fill()).into());
    parts.push(status_bar(host, document));
    column(parts).into()
}

/// 文本：原文用 Tondo 的查看器，Markdown 画成排好的文章，CSV 画成表，换着看时淡过去。文档还没开好时说一声。
fn text_body<H: PreviewHost>(host: &H, path: &Path, surface: PreviewLoadSurface) -> Element<H> {
    let (look, body) = match text_document(host, path) {
        None => {
            let waiting = centered(caption(tr!("Text preview is not ready")));
            ("没开好", waiting)
        }
        Some(document) if document.shows_rendered_markdown() => match document.markdown_shared() {
            Some(markdown) => ("文章", rendered_markdown(host, document, markdown, surface)),
            None => ("名字", centered(named(host, path))),
        },
        Some(document) if document.shows_table() => match document.table() {
            Some(table) => ("表", rendered_keys(delimited_table(table), false)),
            None => ("名字", centered(named(host, path))),
        },
        Some(document) => {
            // 搜索条、跳行条在文字上方；读不下去时下面一行说明。
            let bar = find_bar(host, document);
            let viewer = text_viewer(path.to_path_buf(), host.text_view()).find_open(bar.is_some());
            let refusal = document.copy_refusal();
            let refused = toast(tr!("The selection is too large to copy."), refusal.shown)
                .occurrence(refusal.occurrence)
                .on_timeout(|host: &mut H| {
                    host.dispatch_preview(PreviewMessage::TextViewer(
                        TextViewerEvent::CopyRefusalSeen,
                    ));
                });
            let body = column![
                unfold(bar),
                Element::from(viewer).keyboard_target(),
                refused,
                unfold(read_error(document)),
            ];
            ("原文", body.into())
        }
    };
    swap(body.key(look)).into()
}

/// 后面的读不下去时最下面的一行。
fn read_error<H: PreviewHost>(document: &TextPreviewDocument) -> Option<Element<H>> {
    let error = document.read_error()?;
    Some(caption(tr!("Could not load more text preview: %1", error)))
}

/// 渲染好的 Markdown：搜索条在上面，下面一篇可以滚、可以选字复制。焦点在文章里时 Esc 关搜索条，
/// F3 / Shift+F3、Ctrl+F 是查找。
fn rendered_markdown<H: PreviewHost>(
    host: &H,
    document: &TextPreviewDocument,
    markdown: Arc<MarkdownDocument>,
    surface: PreviewLoadSurface,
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
        let zoom = f32::from(host.text_view().zoom_percent) / 100.0;
        let article = article
            .zoom(zoom)
            .place(document.reading_places().on(surface));
        let page = Element::from(article).keyboard_target();
        scroll(container(page).padding(Edges::symmetric(12.0, 16.0))).into()
    };
    // 里面的滚动区按着 Ctrl 不滚，交到这里放大缩小。
    let article = gestures(article)
        .wheel_needs_ctrl()
        .on_wheel(|host: &mut H, wheel, _, _| {
            let (Wheel::Steps(turned) | Wheel::Distance(turned)) = wheel;
            let change = match turned > 0.0 {
                true => TextViewChange::ZoomIn,
                false => TextViewChange::ZoomOut,
            };
            host.dispatch_preview(PreviewMessage::TextViewer(TextViewerEvent::ChangeView(
                change,
            )));
        });
    column![
        unfold(bar),
        rendered_keys(article, bar_open),
        unfold(read_error(document)),
    ]
    .into()
}

/// 渲染的样子不是查看器，外面接住查找和字号的键；表格里没有查找条，一查就回到原文。
fn rendered_keys<H: PreviewHost>(content: impl Into<Element<H>>, bar_open: bool) -> Element<H> {
    let keys = move |input: &KeyInput| {
        let (ctrl, shift) = (input.modifiers.ctrl, input.modifiers.shift);
        let text = input.text.as_deref().map(str::to_ascii_lowercase);
        let event = match (input.key, text.as_deref()) {
            (Key::Escape, _) if bar_open => TextViewerEvent::Find(FindEvent::Close),
            (Key::Function(3), _) if shift => {
                TextViewerEvent::Find(FindEvent::Step(SearchDirection::Backward))
            }
            (Key::Function(3), _) => {
                TextViewerEvent::Find(FindEvent::Step(SearchDirection::Forward))
            }
            (_, Some("f")) if ctrl => TextViewerEvent::Find(FindEvent::OpenSearch { seed: None }),
            (_, Some("=" | "+")) if ctrl => TextViewerEvent::ChangeView(TextViewChange::ZoomIn),
            (_, Some("-" | "_")) if ctrl => TextViewerEvent::ChangeView(TextViewChange::ZoomOut),
            (_, Some("0")) if ctrl => TextViewerEvent::ChangeView(TextViewChange::ZoomReset),
            _ => return None,
        };
        let message = PreviewMessage::TextViewer(event);
        Some(Box::new(move |host: &mut H| host.dispatch_preview(message)) as KeyAction<H>)
    };
    shortcuts(content, keys).into()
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

/// 分页文档：搜索开着时搜索条在上面，下面是能滚的页；预览窗口里底下一直浮着缩放和页码。停靠栏里没有（键盘照旧）。
fn paged_document<H: PreviewHost>(
    host: &H,
    surface: PreviewLoadSurface,
    document: &PagedDocumentPreview,
) -> Element<H> {
    let pages = Element::from(document_view(surface)).keyboard_target();
    let pages: Element<H> = match surface {
        PreviewLoadSurface::MainWindow => pages,
        PreviewLoadSurface::StandaloneWindow => hover_overlay(pages, page_bar(host, document))
            .keep(true)
            .into(),
    };
    column![unfold(document_find_bar(host, document)), pages].into()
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
