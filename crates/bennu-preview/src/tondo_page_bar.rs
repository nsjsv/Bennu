//! 预览窗口里分页文档底下那一条：缩小、比例、放大、回到铺满宽度，第几页（点进去打页码，回车跳过去）/ 一共几页。

use bennu_localization::tr;
use bennu_theme::icons::IconSymbol;
use tondo_ui::{container, icon_button, row, space, text, text_input, tooltip, Align, Element};

use crate::document_preview::{DocumentPreviewMessage, DocumentZoom, PagedDocumentPreview};
use crate::preview_message::PreviewMessage;
use crate::tondo_panel::{floating_bar, PreviewHost};

const PERCENT_WIDTH: f32 = 52.0;
const PAGE_NUMBER_WIDTH: f32 = 64.0;

fn send<H: PreviewHost>(message: DocumentPreviewMessage) -> impl Fn(&mut H) + 'static {
    move |host: &mut H| host.dispatch_preview(PreviewMessage::DocumentPreview(message.clone()))
}

pub(crate) fn page_bar<H: PreviewHost>(host: &H, document: &PagedDocumentPreview) -> Element<H> {
    let zoom = |symbol, zoom| {
        icon_button(host.symbol(symbol)).on_press(send::<H>(DocumentPreviewMessage::Zoomed(zoom)))
    };
    // 已经铺满时按不动，但不拿掉：条一变宽，接着点放大就点到别的按钮上了。
    let fit_width = match document.zoom() == 1.0 {
        true => icon_button(host.symbol(IconSymbol::Maximize)),
        false => zoom(IconSymbol::Maximize, DocumentZoom::FitWidth),
    };
    let number = document.page_number_text();
    let page = text_input(number.clone())
        .select_on_focus(0..number.len())
        .on_change(|host: &mut H, draft| {
            host.dispatch_preview(PreviewMessage::DocumentPreview(
                DocumentPreviewMessage::PageNumberEdited(draft),
            ))
        })
        .on_submit(send::<H>(DocumentPreviewMessage::PageNumberSubmitted))
        .on_cancel(send::<H>(DocumentPreviewMessage::PageNumberAbandoned))
        .on_focus(|host: &mut H, focused| {
            if !focused {
                host.dispatch_preview(PreviewMessage::DocumentPreview(
                    DocumentPreviewMessage::PageNumberAbandoned,
                ));
            }
        })
        .width(PAGE_NUMBER_WIDTH);
    let parts: Vec<Element<H>> = vec![
        tooltip(
            zoom(IconSymbol::ZoomOut, DocumentZoom::Out),
            tr!("Zoom Out"),
        )
        .into(),
        container(text(format!("{:.0}%", document.zoom() * 100.0)))
            .width(PERCENT_WIDTH)
            .align_x(Align::Center)
            .into(),
        tooltip(zoom(IconSymbol::ZoomIn, DocumentZoom::In), tr!("Zoom In")).into(),
        tooltip(fit_width, tr!("Fit to Width")).into(),
        space(8.0, 0.0).into(),
        container(page).named(tr!("Page")).into(),
        text(format!("/ {}", document.page_count())).into(),
        space(6.0, 0.0).into(),
    ];
    floating_bar(row(parts).gap(2.0).align(Align::Center)).into()
}
