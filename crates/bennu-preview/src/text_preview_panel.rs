//! 文本/Markdown 预览面板：自 app-ui view/text_preview_panel.rs 下沉。
//! 查看器（Paragraph 泛型部件）由宿主实例化注入；Markdown 渲染的滚动接线经
//! ScrollRegionWiring 注入。查看器自己就是滚动区，外面只包细线滑块。

use bennu_theme::controls::{segmented_choice_row, SegmentedChoice};
use bennu_theme::scrollbar::{enhanced_scrollbar, enhanced_scrollbar_both, ScrollbarAxis};

use crate::markdown_keys::markdown_keys;
use crate::markdown_preview::{markdown_preview_body, MarkdownMarks};
use crate::panel_text::readable_text;
use crate::preview_message::PreviewMessage;
use crate::scroll_wiring::ScrollRegionWiring;
use crate::text_document::{FindEvent, TextViewerEvent};
use crate::text_find_bar::text_find_bar;
use crate::text_highlight::HighlightPalette;
use crate::text_preview::{
    MarkdownModeChoice, MarkdownPreviewMode, TextPreviewDocument, TextPreviewFormat,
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
    let body: Element<'a, Message> = match document.format() {
        TextPreviewFormat::Plain => body.into(),
        TextPreviewFormat::Markdown => column![
            markdown_mode_switch(MarkdownModeChoice::for_document(document)),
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

/// 正文：Markdown 按当前模式渲染或原文；搜索条/跳行条在上面，读不下去时下面一行说明。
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
            markdown_keys(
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
        // 不换行时多一条横向细线滑块。
        None => {
            let viewer = plain_viewer(document, view);
            if view.wrap {
                enhanced_scrollbar(viewer, ScrollbarAxis::Vertical)
            } else {
                enhanced_scrollbar_both(viewer)
            }
        }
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

/// 渲染/原文切换行。超过 2 MB 的 Markdown 没有渲染全文，「渲染」置灰并说明原因。
fn markdown_mode_switch<Message>(choice: MarkdownModeChoice) -> Element<'static, Message>
where
    Message: 'static + Clone + From<PreviewMessage>,
{
    let select = |mode| {
        Some(Message::from(PreviewMessage::MarkdownPreviewModeSelected(
            mode,
        )))
    };
    let (selected, rendered_message, rendered_tooltip) = match choice {
        MarkdownModeChoice::Switchable(mode) => (mode, select(MarkdownPreviewMode::Rendered), None),
        MarkdownModeChoice::RawOnly => (
            MarkdownPreviewMode::Raw,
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
            label: tr!("Rendered"),
            selected: selected == MarkdownPreviewMode::Rendered,
            message: rendered_message,
            tooltip: rendered_tooltip,
        },
        SegmentedChoice {
            label: tr!("Raw"),
            selected: selected == MarkdownPreviewMode::Raw,
            message: select(MarkdownPreviewMode::Raw),
            tooltip: None,
        },
    ])
}
