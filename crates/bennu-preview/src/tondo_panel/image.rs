//! 图片：贴着看的和窗口里能放大的，还有它底下那条缩放。

use std::path::Path;

use bennu_localization::tr;
use bennu_theme::icons::IconSymbol;
use bennu_ui_types::mouse::ScrollDelta;
use tondo_ui::keyboard::{Key, KeyInput};
use tondo_ui::{
    button, come_and_go, container, fill, gestures, hover_overlay, icon_button, layers, row, space,
    swap, text, tooltip, zoom_image, Align, Container, Element, KeyAction, Swap, Tone, Wheel,
    ZoomImage,
};

use crate::engine::PreviewLoadSurface;
use crate::image_info_text::image_info_rows;
use crate::image_preview_viewport::PreviewImageViewportMessage;
use crate::preview::{image_preview_size, ImagePreviewContent, PreviewSize};
use crate::preview_message::{ImageStep, PreviewMessage};
use crate::tondo_media::info_card;
use crate::zoom_tiles::ZoomDetail;

use super::{ContentKey, PreviewHost};

/// 预览窗口里浮在底下的条里面留多少，图片那条的百分比那格多宽。
const FLOATING_BAR_PADDING: f32 = 6.0;
const ZOOM_PERCENT_WIDTH: f32 = 52.0;
/// 百分比和 100% 差这么多以内算 1:1（缩放倍率是浮点连乘出来的）。
const ACTUAL_SIZE_TOLERANCE_PERCENT: f32 = 0.5;
/// 图片都认成同一份内容：一张接一张看时新的在底下、旧的从上面淡掉（[`image_media`]），不从底色过一下。
pub(super) const IMAGE_KEY: ContentKey = ("image", std::path::PathBuf::new());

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
pub(super) fn image_media<H: PreviewHost>(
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
pub(super) fn image_window<H: PreviewHost>(host: &H, content: &ImagePreviewContent) -> Element<H> {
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
        let fit = icon_button(host.symbol(IconSymbol::Maximize))
            .on_press(viewport(PreviewImageViewportMessage::FitOrActualToggled));
        tooltip(fit, tr!("Fit to Window")).into()
    } else {
        let actual =
            button("1:1").on_press(viewport(PreviewImageViewportMessage::FitOrActualToggled));
        tooltip(actual, tr!("Actual Size")).into()
    };
    row![
        tooltip(
            icon_button(host.symbol(IconSymbol::ZoomOut))
                .on_press(viewport(PreviewImageViewportMessage::ZoomedOut)),
            tr!("Zoom Out"),
        ),
        container(text(format!("{percent:.0}%")))
            .width(ZOOM_PERCENT_WIDTH)
            .align_x(Align::Center),
        tooltip(
            icon_button(host.symbol(IconSymbol::ZoomIn))
                .on_press(viewport(PreviewImageViewportMessage::ZoomedIn)),
            tr!("Zoom In"),
        ),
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
