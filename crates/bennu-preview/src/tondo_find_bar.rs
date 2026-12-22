//! Tondo 画的文本搜索条、跳行条：和 iced 版（`text_find_bar`）看的是文档里同一份查找状态（[`FindBar`]）。
//! 打开时键盘给输入框、原来的字全选（直接打字就换掉）。输入框拿着焦点时 Esc 关条、回车下一处（跳行条是跳过去）、
//! Shift+回车上一处、F3 / Shift+F3、Ctrl+F、Ctrl+G 由外面一层接住（[`shortcuts`]）。

use bennu_localization::tr;
use bennu_theme::icons::IconSymbol;
use tondo_ui::keyboard::{Key, KeyInput};
use tondo_ui::{
    chip, container, fill, icon_button, row, shortcuts, text, text_input, tooltip, Align, Edges,
    Element, KeyAction, TextSize, Tone,
};

use crate::document_preview::{
    DocumentPreviewMessage, DocumentTextLayer, DocumentTextMessage, PagedDocumentPreview,
};
use crate::preview_message::PreviewMessage;
use crate::text_document::{
    FindBar, FindEvent, LineCountStatus, SearchDirection, TextPreviewDocument, TextViewerEvent,
};
use crate::text_find_bar::summary_label;
use crate::tondo_panel::PreviewHost;

fn find(event: FindEvent) -> PreviewMessage {
    PreviewMessage::TextViewer(TextViewerEvent::Find(event))
}

/// 交一条查找的消息。
fn send<H: PreviewHost>(event: FindEvent) -> impl Fn(&mut H) + 'static {
    move |host: &mut H| host.dispatch_preview(find(event.clone()))
}

/// 条开着时的条；没开时 None。
pub(crate) fn find_bar<H: PreviewHost>(
    host: &H,
    document: &TextPreviewDocument,
) -> Option<Element<H>> {
    let bar = document.find_bar()?;
    let goto = matches!(bar, FindBar::GotoLine { .. });
    let content = match bar {
        FindBar::Search => search_row(host, document),
        FindBar::GotoLine { input } => goto_row(host, document, input),
    };
    let keys = move |input: &KeyInput| {
        let modifiers = input.modifiers;
        let text = input.text.as_deref().map(str::to_ascii_lowercase);
        let event = match (input.key, text.as_deref()) {
            (Key::Enter, _) if goto => FindEvent::GotoSubmitted,
            (Key::Enter | Key::Function(3), _) if modifiers.shift => {
                FindEvent::Step(SearchDirection::Backward)
            }
            (Key::Enter | Key::Function(3), _) => FindEvent::Step(SearchDirection::Forward),
            (_, Some("f")) if modifiers.ctrl => FindEvent::OpenSearch { seed: None },
            (_, Some("g")) if modifiers.ctrl => FindEvent::OpenGoto,
            _ => return None,
        };
        Some(Box::new(send::<H>(event)) as KeyAction<H>)
    };
    let bar = container(content)
        .padding(Edges::symmetric(4.0, 8.0))
        .width(fill());
    // 又要了一次焦点时换一个身份，里面的输入框重新拿焦点、全选。
    let bar: Element<H> = shortcuts(bar, keys).into();
    Some(bar.key(host.preview_engine().find_focus_request))
}

fn search_row<H: PreviewHost>(host: &H, document: &TextPreviewDocument) -> Element<H> {
    let query = document.search_query();
    let searching = document.search_summary().is_some();
    let arrow = |symbol, direction| {
        let button = icon_button(host.symbol(symbol));
        match searching {
            true => button.on_press(send::<H>(FindEvent::Step(direction))),
            false => button,
        }
    };
    row(vec![
        input(query.text.clone(), tr!("Search"))
            .on_change(|host: &mut H, text| {
                host.dispatch_preview(find(FindEvent::QueryChanged(text)))
            })
            .into(),
        tooltip(
            chip("Aa", query.case_sensitive)
                .on_toggle(|host: &mut H, _| host.dispatch_preview(find(FindEvent::CaseToggled))),
            tr!("Match case"),
        )
        .into(),
        text(summary_label(document.search_summary()))
            .size(TextSize::Caption)
            .tone(Tone::Muted)
            .into(),
        arrow(IconSymbol::ArrowUp, SearchDirection::Backward).into(),
        arrow(IconSymbol::ArrowDown, SearchDirection::Forward).into(),
        close(host),
    ])
    .gap(6.0)
    .align(Align::Center)
    .into()
}

fn goto_row<H: PreviewHost>(host: &H, document: &TextPreviewDocument, value: &str) -> Element<H> {
    let placeholder = match document.line_count_status() {
        LineCountStatus::Done { total } => tr!("Line number (1–%1)", total),
        LineCountStatus::Counting { .. } => tr!("Line number (counting lines…)"),
    };
    let mut parts: Vec<Element<H>> = vec![
        text(tr!("Go to line")).size(TextSize::Caption).into(),
        input(value.to_owned(), placeholder)
            .on_change(|host: &mut H, input| {
                host.dispatch_preview(find(FindEvent::GotoInputChanged(input)))
            })
            .into(),
    ];
    if document.goto_in_flight() {
        parts.push(
            text(tr!("Finding the line…"))
                .size(TextSize::Caption)
                .tone(Tone::Muted)
                .into(),
        );
    }
    parts.push(close(host));
    row(parts).gap(6.0).align(Align::Center).into()
}

/// 条里的输入框：一打开就拿键盘焦点，原来的字全选；Esc 关条。
fn input<H: PreviewHost>(value: String, placeholder: String) -> tondo_ui::TextInput<H> {
    let length = value.len();
    text_input(value)
        .placeholder(placeholder)
        .autofocus()
        .select_on_focus(0..length)
        .on_cancel(send::<H>(FindEvent::Close))
        .width(fill())
}

fn close<H: PreviewHost>(host: &H) -> Element<H> {
    icon_button(host.symbol(IconSymbol::Close))
        .on_press(send::<H>(FindEvent::Close))
        .into()
}

fn document_text(message: DocumentTextMessage) -> PreviewMessage {
    PreviewMessage::DocumentPreview(DocumentPreviewMessage::Text(message))
}

fn send_document<H: PreviewHost>(message: DocumentTextMessage) -> impl Fn(&mut H) + 'static {
    move |host: &mut H| host.dispatch_preview(document_text(message.clone()))
}

/// 分页文档的搜索条（和文本的一样：输入、区分大小写、「3/17」、上一处、下一处、关闭）；没开时 None。文档还在读
/// 文字层时数字那里说「正在读文档的文字」。
pub(crate) fn document_find_bar<H: PreviewHost>(
    host: &H,
    document: &PagedDocumentPreview,
) -> Option<Element<H>> {
    let search = document.search()?;
    let searching = !search.matches.is_empty();
    let arrow = |symbol, direction| {
        let button = icon_button(host.symbol(symbol));
        match searching {
            true => button.on_press(send_document::<H>(DocumentTextMessage::Stepped(direction))),
            false => button,
        }
    };
    let status = match document.text_layer() {
        DocumentTextLayer::NotLoaded | DocumentTextLayer::Loading => {
            tr!("Reading the document's text…")
        }
        DocumentTextLayer::Failed(error) => error.clone(),
        DocumentTextLayer::Ready(_) => summary_label(document.search_summary()),
    };
    let length = search.query.len();
    let content = row(vec![
        text_input(search.query.clone())
            .placeholder(tr!("Search"))
            .autofocus()
            .select_on_focus(0..length)
            .on_cancel(send_document::<H>(DocumentTextMessage::SearchClosed))
            .on_change(|host: &mut H, query| {
                host.dispatch_preview(document_text(DocumentTextMessage::QueryChanged(query)))
            })
            .width(fill())
            .into(),
        tooltip(
            chip("Aa", search.case_sensitive).on_toggle(|host: &mut H, _| {
                host.dispatch_preview(document_text(DocumentTextMessage::CaseToggled))
            }),
            tr!("Match case"),
        )
        .into(),
        text(status)
            .size(TextSize::Caption)
            .tone(Tone::Muted)
            .into(),
        arrow(IconSymbol::ArrowUp, SearchDirection::Backward).into(),
        arrow(IconSymbol::ArrowDown, SearchDirection::Forward).into(),
        icon_button(host.symbol(IconSymbol::Close))
            .on_press(send_document::<H>(DocumentTextMessage::SearchClosed))
            .into(),
    ])
    .gap(6.0)
    .align(Align::Center);
    let keys = move |input: &KeyInput| {
        let text = input.text.as_deref().map(str::to_ascii_lowercase);
        let backward = input.modifiers.shift;
        let message = match (input.key, text.as_deref()) {
            (Key::Enter | Key::Function(3), _) if backward => {
                DocumentTextMessage::Stepped(SearchDirection::Backward)
            }
            (Key::Enter | Key::Function(3), _) => {
                DocumentTextMessage::Stepped(SearchDirection::Forward)
            }
            // 文档没有跳行：Ctrl+G 也回到搜索框。
            (_, Some("f" | "g")) if input.modifiers.ctrl => DocumentTextMessage::SearchOpened,
            _ => return None,
        };
        Some(Box::new(send_document::<H>(message)) as KeyAction<H>)
    };
    let bar = container(content)
        .padding(Edges::symmetric(4.0, 8.0))
        .width(fill());
    // 又要了一次焦点时换一个身份，里面的输入框重新拿焦点、全选。
    let bar: Element<H> = shortcuts(bar, keys).into();
    Some(bar.key(host.preview_engine().find_focus_request))
}
