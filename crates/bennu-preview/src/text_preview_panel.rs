//! 文本/Markdown 预览面板：自 app-ui view/text_preview_panel.rs 下沉。
//! 查看器（Paragraph 泛型部件）由宿主实例化注入；Markdown 渲染的滚动接线经
//! ScrollRegionWiring 注入。查看器自己就是滚动区，外面只包细线滑块。

use bennu_theme::controls::{segmented_choice_row, SegmentedChoice};
use bennu_theme::scrollbar::{enhanced_scrollbar, enhanced_scrollbar_both, ScrollbarAxis};

use crate::delimited_table::DelimitedTable;
use crate::markdown_preview::{markdown_preview_body, MarkdownMarks};
use crate::panel_text::readable_text;
use crate::preview_message::PreviewMessage;
use crate::rendered_keys::rendered_keys;
use crate::scroll_wiring::ScrollRegionWiring;
use crate::table_grid::table_grid;
use crate::text_document::{FindEvent, TextViewerEvent};
use crate::text_find_bar::text_find_bar;
use crate::text_highlight::HighlightPalette;
use crate::text_preview::{
    RenderedModeChoice, RenderedPreviewMode, TextPreviewDocument, TextPreviewFormat,
};
use crate::text_status_bar::text_status_bar;
use crate::text_view::TextViewSettings;
use bennu_localization::tr;
use iced::widget::{column, Column};
use iced::Element;

pub fn text_preview_panel<'a, Message>(
    document: Option<&'a TextPreviewDocument>,
    view: TextViewSettings,
    palette: HighlightPalette,
    plain_viewer: impl Fn(&'a TextPreviewDocument, TextViewSettings) -> Element<'a, Message> + 'a,
    markdown_scroll: ScrollRegionWiring<'a, Message>,
) -> Column<'a, Message>
where
    Message: 'static + Clone + From<PreviewMessage>,
{
    let Some(document) = document else {
        return text_not_ready();
    };
    let body = text_body(document, view, palette, plain_viewer, markdown_scroll);
    let switch_labels = match document.format() {
        TextPreviewFormat::Plain => None,
        TextPreviewFormat::Markdown => Some((tr!("Rendered"), tr!("Raw"))),
        TextPreviewFormat::Delimited => Some((tr!("Table"), tr!("Text"))),
    };
    let body: Element<'a, Message> = match switch_labels {
        None => body.into(),
        Some((rendered_label, raw_label)) => column![
            rendered_mode_switch(
                RenderedModeChoice::for_document(document),
                rendered_label,
                raw_label,
            ),
            body
        ]
        .spacing(8)
        .into(),
    };
    column![body, text_status_bar(document, view)]
}

/// 侧边面板：只有正文，没有渲染/原文切换和状态栏（Markdown 跟着当前模式）。
pub(crate) fn docked_text_panel<'a, Message>(
    document: Option<&'a TextPreviewDocument>,
    view: TextViewSettings,
    palette: HighlightPalette,
    plain_viewer: impl Fn(&'a TextPreviewDocument, TextViewSettings) -> Element<'a, Message> + 'a,
    markdown_scroll: ScrollRegionWiring<'a, Message>,
) -> Column<'a, Message>
where
    Message: 'static + Clone + From<PreviewMessage>,
{
    match document {
        Some(document) => text_body(document, view, palette, plain_viewer, markdown_scroll),
        None => text_not_ready(),
    }
}

fn text_not_ready<'a, Message>() -> Column<'a, Message> {
    column![readable_text(tr!("Text preview is not ready"))]
}

/// 正文：Markdown、CSV 按当前模式渲染或原文；搜索条/跳行条在上面，读不下去时下面一行说明。
fn text_body<'a, Message>(
    document: &'a TextPreviewDocument,
    view: TextViewSettings,
    palette: HighlightPalette,
    plain_viewer: impl Fn(&'a TextPreviewDocument, TextViewSettings) -> Element<'a, Message> + 'a,
    markdown_scroll: ScrollRegionWiring<'a, Message>,
) -> Column<'a, Message>
where
    Message: 'static + Clone + From<PreviewMessage>,
{
    let body: Element<'a, Message> = match document
        .markdown()
        .filter(|_| document.shows_rendered_markdown())
    {
        Some(markdown) => {
            let (matches, current) = document.rendered_search().unwrap_or((&[], None));
            let escape = document.find_bar().map(|_| {
                Message::from(PreviewMessage::TextViewer(TextViewerEvent::Find(
                    FindEvent::Close,
                )))
            });
            rendered_keys(
                markdown_preview_body(
                    markdown,
                    view,
                    palette,
                    MarkdownMarks { matches, current },
                    markdown_scroll,
                ),
                escape,
            )
        }
        None => match document.table().filter(|_| document.shows_table()) {
            // 表格里没有搜索条，Esc 交给宿主。
            Some(table) => rendered_keys(delimited_table_body(table, markdown_scroll), None),
            // 不换行时多一条横向细线滑块。
            None => {
                let viewer = plain_viewer(document, view);
                if view.wrap {
                    enhanced_scrollbar(viewer, ScrollbarAxis::Vertical)
                } else {
                    enhanced_scrollbar_both(viewer)
                }
            }
        },
    };
    // 搜索条/跳行条在文字上方。
    let mut panel = match text_find_bar(document) {
        Some(bar) => column![bar, body],
        None => column![body],
    };
    if let Some(error) = document.read_error() {
        panel = panel.push(readable_text(tr!(
            "Could not load more text preview: %1",
            error
        )));
    }
    panel
}

fn delimited_table_body<'a, Message>(
    table: &DelimitedTable,
    scroll: ScrollRegionWiring<'a, Message>,
) -> Element<'a, Message>
where
    Message: 'static + Clone + From<PreviewMessage>,
{
    table_grid(
        &table.columns,
        table.rows.iter().cloned(),
        table
            .truncated
            .then(|| tr!("Only the first %1 rows are shown.", table.rows.len())),
        scroll,
    )
}

/// 渲染/原文切换行。超过 2 MB 的 Markdown 没有渲染全文，「渲染」置灰并说明原因。
fn rendered_mode_switch<Message>(
    choice: RenderedModeChoice,
    rendered_label: String,
    raw_label: String,
) -> Element<'static, Message>
where
    Message: 'static + Clone + From<PreviewMessage>,
{
    let select = |mode| {
        Some(Message::from(PreviewMessage::RenderedPreviewModeSelected(
            mode,
        )))
    };
    let (selected, rendered_message, rendered_tooltip) = match choice {
        RenderedModeChoice::Switchable(mode) => (mode, select(RenderedPreviewMode::Rendered), None),
        RenderedModeChoice::RawOnly => (
            RenderedPreviewMode::Raw,
            None,
            Some(tr!(
                "This file is larger than %1, so only the raw text is shown.",
                crate::formatting::format_file_size(
                    crate::text_document::MARKDOWN_RENDER_LIMIT_BYTES
                )
            )),
        ),
    };
    segmented_choice_row(vec![
        SegmentedChoice {
            label: rendered_label,
            selected: selected == RenderedPreviewMode::Rendered,
            message: rendered_message,
            tooltip: rendered_tooltip,
        },
        SegmentedChoice {
            label: raw_label,
            selected: selected == RenderedPreviewMode::Raw,
            message: select(RenderedPreviewMode::Raw),
            tooltip: None,
        },
    ])
}
