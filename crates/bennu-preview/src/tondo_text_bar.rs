//! 预览窗口里文本上下的两条：能渲染的（Markdown、CSV）上面切换渲染和原文；下面一条状态栏写编码（点开换一种）、自动
//! 换行、缩放、第几行。放不下时缩放、换行、编码依次收进「更多」，第几行一直在。停靠栏里没有这两条。

use bennu_localization::tr;
use bennu_theme::icons::IconSymbol;
use encoding_rs::{
    Encoding, BIG5, EUC_JP, EUC_KR, GB18030, GBK, IBM866, ISO_2022_JP, ISO_8859_10, ISO_8859_13,
    ISO_8859_14, ISO_8859_15, ISO_8859_16, ISO_8859_2, ISO_8859_3, ISO_8859_4, ISO_8859_5,
    ISO_8859_6, ISO_8859_7, ISO_8859_8, ISO_8859_8_I, KOI8_R, KOI8_U, MACINTOSH, SHIFT_JIS,
    UTF_16BE, UTF_16LE, UTF_8, WINDOWS_1250, WINDOWS_1251, WINDOWS_1252, WINDOWS_1253,
    WINDOWS_1254, WINDOWS_1255, WINDOWS_1256, WINDOWS_1257, WINDOWS_1258, WINDOWS_874,
    X_MAC_CYRILLIC,
};
use tondo_ui::{
    choice_button, column, container, fill, icon, item, menu_item, overflow_row, row, rule,
    segmented, space, text, tooltip, Align, Corner, Edges, Element, Icon, MenuItem, TextSize, Tone,
    Yields,
};

use crate::formatting::format_file_size;
use crate::preview_message::PreviewMessage;
use crate::text_document::{
    LineCountStatus, TextPreviewDocument, TextViewerEvent, MARKDOWN_RENDER_LIMIT_BYTES,
};
use crate::text_preview::{RenderedPreviewMode, TextPreviewFormat};
use crate::text_status_bar::group_digits;
use crate::text_view::{TextViewChange, TEXT_VIEW_DEFAULT_ZOOM_PERCENT};
use crate::tondo_panel::PreviewHost;

const BAR_HEIGHT: f32 = 32.0;
const BAR_INSET: f32 = 8.0;
/// 栏里一项的字离它的底边多远。
const ITEM_PADDING: (f32, f32) = (4.0, 8.0);
const CHEVRON: f32 = 12.0;

/// 切换渲染和原文的那一条多高：换成编辑器时它没了，字还停在原处靠它算。
pub const RENDERED_SWITCH_HEIGHT: f32 = 52.0;

/// 渲染和原文的切换；没有渲染样子的格式没有。太大没渲染的说一声为什么只有原文。
pub(crate) fn rendered_mode_switch<H: PreviewHost>(
    document: &TextPreviewDocument,
) -> Option<Element<H>> {
    let (rendered, raw) = match document.format() {
        TextPreviewFormat::Plain => return None,
        TextPreviewFormat::Markdown => (tr!("Rendered"), tr!("Raw")),
        TextPreviewFormat::Delimited => (tr!("Table"), tr!("Text")),
    };
    let content: Element<H> = if document.has_rendered_form() {
        let selected = match document.rendered_preview_mode() {
            RenderedPreviewMode::Rendered => 0,
            RenderedPreviewMode::Raw => 1,
        };
        segmented([rendered, raw], selected)
            .on_select(|host: &mut H, index| {
                let mode = match index {
                    0 => RenderedPreviewMode::Rendered,
                    _ => RenderedPreviewMode::Raw,
                };
                host.dispatch_preview(PreviewMessage::RenderedPreviewModeSelected(mode))
            })
            .into()
    } else {
        text(tr!(
            "This file is larger than %1, so only the raw text is shown.",
            format_file_size(MARKDOWN_RENDER_LIMIT_BYTES)
        ))
        .size(TextSize::Caption)
        .tone(Tone::Muted)
        .into()
    };
    Some(
        container(content)
            .padding(Edges::symmetric(0.0, BAR_INSET))
            .align_x(Align::Center)
            .align_y(Align::Center)
            .width(fill())
            .height(RENDERED_SWITCH_HEIGHT)
            .into(),
    )
}

/// 收进「更多」的是哪一项。
#[derive(Clone, Copy)]
enum Folding {
    Encoding,
    Wrap,
    Zoom,
}

pub(crate) fn status_bar<H: PreviewHost>(host: &H, document: &TextPreviewDocument) -> Element<H> {
    let view = host.text_view();
    let encoding = document.encoding();
    let caption = |words: String| text(words).size(TextSize::Caption).tone(Tone::Muted);
    let padded = |content: Element<H>| {
        container(content)
            .padding(Edges::symmetric(ITEM_PADDING.0, ITEM_PADDING.1))
            .corner(Corner::Row)
    };
    let mut folding = vec![Folding::Encoding];
    let mut items: Vec<(Element<H>, Yields)> = vec![(
        choice_button(
            padded(
                row![
                    caption(encoding.name().to_owned()),
                    icon(Icon::ChevronDown).size(CHEVRON).tone(Tone::Muted),
                ]
                .gap(4.0)
                .align(Align::Center)
                .into(),
            ),
            move |_: &H| encoding_choices(encoding),
        )
        .into(),
        Yields::Folds,
    )];
    // 渲染的样子不按行排，换行管不着；表格的字号也不跟着缩放。
    if !document.shows_rendered_form() {
        let label = padded(caption(tr!("Wrap Lines")).into());
        let label = match view.wrap {
            true => label.background(Tone::High),
            false => label,
        };
        folding.push(Folding::Wrap);
        items.push((
            item(label)
                .on_press(|host: &mut H| host.dispatch_preview(changed(TextViewChange::ToggleWrap)))
                .into(),
            Yields::Folds,
        ));
    }
    if !document.shows_table() {
        folding.push(Folding::Zoom);
        items.push((
            tooltip(
                item(padded(caption(zoom_label(view.zoom_percent)).into())).on_press(
                    |host: &mut H| host.dispatch_preview(changed(TextViewChange::ZoomReset)),
                ),
                zoom_label(TEXT_VIEW_DEFAULT_ZOOM_PERCENT),
            )
            .into(),
            Yields::Folds,
        ));
    }
    items.push((space(fill(), 0.0).into(), Yields::Rest(0.0)));
    if document.too_large_to_highlight() {
        items.push((caption(tr!("Too large to highlight")).into(), Yields::Never));
    }
    items.push((
        padded(caption(position_label(document)).into()).into(),
        Yields::Never,
    ));
    let more = container(
        icon(host.symbol(IconSymbol::ChevronsRight))
            .size(CHEVRON)
            .tone(Tone::Muted),
    )
    .padding(Edges::symmetric(ITEM_PADDING.0, ITEM_PADDING.1));
    let bar = overflow_row(items, more, tr!("More"), move |host: &H, folded| {
        folded
            .iter()
            .map(|index| {
                folded_item(
                    folding[*index],
                    encoding,
                    host.text_view().zoom_percent,
                    host.text_view().wrap,
                )
            })
            .collect()
    })
    .gap(2.0);
    bottom_bar(bar)
}

/// 内容底下的一条：上面一道线隔开，里面的东西上下居中、左右离边。
fn bottom_bar<H: PreviewHost>(content: impl Into<Element<H>>) -> Element<H> {
    column![
        rule(),
        container(content)
            .padding(Edges::symmetric(0.0, BAR_INSET))
            .align_y(Align::Center)
            .width(fill())
            .height(BAR_HEIGHT),
    ]
    .width(fill())
    .into()
}

/// 只写着一句的底条，字和 [`status_bar`] 里第一项的字对齐。
pub(crate) fn bottom_words<H: PreviewHost>(words: String) -> Element<H> {
    bottom_bar(
        container(text(words).size(TextSize::Caption).tone(Tone::Muted))
            .padding(Edges::symmetric(ITEM_PADDING.0, ITEM_PADDING.1)),
    )
}

fn folded_item<H: PreviewHost>(
    folding: Folding,
    encoding: &'static Encoding,
    zoom_percent: u16,
    wrap: bool,
) -> MenuItem<H> {
    match folding {
        Folding::Encoding => menu_item(encoding.name()).submenu(encoding_choices(encoding)),
        Folding::Wrap => menu_item(tr!("Wrap Lines"))
            .checked(wrap)
            .on_press(|host: &mut H| host.dispatch_preview(changed(TextViewChange::ToggleWrap))),
        Folding::Zoom => menu_item(zoom_label(zoom_percent))
            .on_press(|host: &mut H| host.dispatch_preview(changed(TextViewChange::ZoomReset))),
    }
}

fn changed(change: TextViewChange) -> PreviewMessage {
    PreviewMessage::TextViewer(TextViewerEvent::ChangeView(change))
}

fn zoom_label(percent: u16) -> String {
    format!("{percent}%")
}

fn encoding_choices<H: PreviewHost>(current: &'static Encoding) -> Vec<MenuItem<H>> {
    encodings()
        .into_iter()
        .map(|(encoding, language)| {
            let label = match language {
                Some(language) => format!("{} · {language}", encoding.name()),
                None => encoding.name().to_owned(),
            };
            menu_item(label)
                .checked(encoding == current)
                .on_press(move |host: &mut H| {
                    host.dispatch_preview(PreviewMessage::TextPreviewEncodingSelected(encoding))
                })
        })
        .collect()
}

/// 可以手动选的编码和用它的语言：先是 Unicode，再按语言分组。
fn encodings() -> [(&'static Encoding, Option<String>); 38] {
    [
        (UTF_8, None),
        (UTF_16LE, None),
        (UTF_16BE, None),
        (GBK, Some(tr!("Simplified Chinese"))),
        (GB18030, Some(tr!("Simplified Chinese"))),
        (BIG5, Some(tr!("Traditional Chinese"))),
        (SHIFT_JIS, Some(tr!("Japanese"))),
        (EUC_JP, Some(tr!("Japanese"))),
        (ISO_2022_JP, Some(tr!("Japanese"))),
        (EUC_KR, Some(tr!("Korean"))),
        (WINDOWS_1252, Some(tr!("Western European"))),
        (ISO_8859_15, Some(tr!("Western European"))),
        (MACINTOSH, Some(tr!("Western European"))),
        (WINDOWS_1250, Some(tr!("Central European"))),
        (ISO_8859_2, Some(tr!("Central European"))),
        (WINDOWS_1251, Some(tr!("Cyrillic"))),
        (ISO_8859_5, Some(tr!("Cyrillic"))),
        (KOI8_R, Some(tr!("Cyrillic"))),
        (KOI8_U, Some(tr!("Cyrillic"))),
        (IBM866, Some(tr!("Cyrillic"))),
        (X_MAC_CYRILLIC, Some(tr!("Cyrillic"))),
        (WINDOWS_1253, Some(tr!("Greek"))),
        (ISO_8859_7, Some(tr!("Greek"))),
        (WINDOWS_1254, Some(tr!("Turkish"))),
        (WINDOWS_1255, Some(tr!("Hebrew"))),
        (ISO_8859_8, Some(tr!("Hebrew"))),
        (ISO_8859_8_I, Some(tr!("Hebrew"))),
        (WINDOWS_1256, Some(tr!("Arabic"))),
        (ISO_8859_6, Some(tr!("Arabic"))),
        (WINDOWS_1257, Some(tr!("Baltic"))),
        (ISO_8859_4, Some(tr!("Baltic"))),
        (ISO_8859_13, Some(tr!("Baltic"))),
        (WINDOWS_1258, Some(tr!("Vietnamese"))),
        (WINDOWS_874, Some(tr!("Thai"))),
        (ISO_8859_3, Some(tr!("South European"))),
        (ISO_8859_10, Some(tr!("Nordic"))),
        (ISO_8859_14, Some(tr!("Celtic"))),
        (ISO_8859_16, Some(tr!("South-Eastern European"))),
    ]
}

/// 「第 120 行，共 35,201 行」；还在数行时「第 120 行，正在统计…」；这一行的行号还不知道、渲染的样子（没有「当前
/// 行」）只说总共几行。
fn position_label(document: &TextPreviewDocument) -> String {
    let viewport = document
        .viewport()
        .filter(|_| !document.shows_rendered_form());
    let line = viewport.and_then(|viewport| {
        let row = viewport
            .cursor
            .map_or(viewport.first_row, |cursor| cursor.row);
        let index = document.row_index_containing(row)?;
        document.rows()[index].line_number
    });
    match (line, document.line_count_status()) {
        (Some(line), LineCountStatus::Done { total }) => {
            tr!("Line %1 of %2", group_digits(line + 1), group_digits(total))
        }
        (Some(line), LineCountStatus::Counting { .. }) => {
            tr!("Line %1, counting lines…", group_digits(line + 1))
        }
        (None, LineCountStatus::Done { total }) => tr!("%1 lines", group_digits(total)),
        (None, LineCountStatus::Counting { .. }) => tr!("Counting lines…"),
    }
}
