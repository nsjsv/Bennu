//! Tondo 画的文本搜索条、跳行条：看的是文档里的查找状态（[`FindBar`]）。文本、分页文档、就地改 Markdown 的窗口用
//! 同一条搜索条（[`search_bar`]）。
//! 打开时键盘给输入框、原来的字全选（直接打字就换掉）。输入框拿着焦点时 Esc 关条、回车下一处（跳行条是跳过去）、
//! Shift+回车上一处、F3 / Shift+F3、Ctrl+F、Ctrl+G 由外面一层接住（[`shortcuts`]）。

use std::ops::Range;
use std::sync::Arc;

use bennu_localization::tr;
use bennu_theme::icons::IconSymbol;
use tondo_ui::keyboard::{Key, KeyInput};
use tondo_ui::{
    chip, container, fill, icon_button, row, shortcuts, text, text_input, tooltip, Align, Edges,
    Element, Icon, KeyAction, Stack, TextInput, TextSize, Tone,
};

use crate::document_preview::{
    DocumentPreviewMessage, DocumentTextLayer, DocumentTextMessage, PagedDocumentPreview,
};
use crate::preview_message::PreviewMessage;
use crate::text_document::{
    FindBar, FindEvent, LineCountStatus, SearchDirection, SearchMatcher, SearchQuery,
    SearchSummary, TextPreviewDocument, TextViewerEvent,
};
use crate::text_find_bar::summary_label;
use crate::tondo_panel::PreviewHost;

pub use crate::tondo_text_viewer::match_color;

/// `text` 里和 `query` 对得上的每一处，按先后。没写要找什么就没有。
pub fn matches_in(text: &str, query: &SearchQuery) -> Arc<[Range<usize>]> {
    let matcher = SearchMatcher::new(query);
    (matcher.iter())
        .flat_map(|matcher| matcher.find_iter(text))
        .collect()
}

/// 一次就数完了的匹配：第几处、一共几处。
pub struct Tally {
    pub ordinal: Option<usize>,
    pub total: usize,
}

impl Tally {
    /// 「3/17」、「没有结果」。
    pub fn label(&self) -> String {
        summary_label(Some(SearchSummary {
            ordinal: self.ordinal.map(|ordinal| ordinal as u64),
            total: self.total as u64,
            finished: true,
        }))
    }
}

/// 搜索条现在是什么样。
pub struct SearchBar {
    pub query: SearchQuery,
    /// 「3/17」、「没有结果」。
    pub status: String,
    /// 有匹配：上一处、下一处点得动。
    pub found: bool,
    /// 第几次要键盘：又要了一次就重新拿焦点、全选。
    pub focus_request: u64,
}

/// 搜索条上做了什么。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchBarEvent {
    Typed(String),
    CaseToggled,
    Step(SearchDirection),
    /// 又按了 Ctrl+F。
    Reopened,
    /// Ctrl+G：跳到第几行。
    LineWanted,
    Closed,
}

/// 搜索条：输入、区分大小写、「3/17」、上一处、下一处、关闭。
pub fn search_bar<H: 'static>(
    bar: SearchBar,
    symbol: impl Fn(IconSymbol) -> Icon,
    act: impl Fn(&mut H, SearchBarEvent) + Clone + 'static,
) -> Element<H> {
    let doing = |event: SearchBarEvent| {
        let act = act.clone();
        move |host: &mut H| act(host, event.clone())
    };
    let arrow = |icon, direction, name| {
        let button = icon_button(symbol(icon));
        let button = match bar.found {
            true => button.on_press(doing(SearchBarEvent::Step(direction))),
            false => button,
        };
        tooltip(button, name).into()
    };
    let close = icon_button(symbol(IconSymbol::Close)).on_press(doing(SearchBarEvent::Closed));
    let typed = act.clone();
    let input = bar_input(bar.query.text.clone(), tr!("Search"))
        .on_cancel(doing(SearchBarEvent::Closed))
        .on_change(move |host: &mut H, text| typed(host, SearchBarEvent::Typed(text)));
    let toggled = doing(SearchBarEvent::CaseToggled);
    let case = chip("Aa", bar.query.case_sensitive).on_toggle(move |host, _| toggled(host));
    let content = row(vec![
        input.into(),
        tooltip(case, tr!("Match case")).into(),
        text(bar.status.clone())
            .size(TextSize::Caption)
            .tone(Tone::Muted)
            .into(),
        arrow(
            IconSymbol::ArrowUp,
            SearchDirection::Backward,
            tr!("Previous Match"),
        ),
        arrow(
            IconSymbol::ArrowDown,
            SearchDirection::Forward,
            tr!("Next Match"),
        ),
        tooltip(close, tr!("Close search")).into(),
    ]);
    let keys = {
        let act = act.clone();
        move |input: &KeyInput| {
            let text = input.text.as_deref().map(str::to_ascii_lowercase);
            let event = match (input.key, text.as_deref()) {
                (Key::Enter | Key::Function(3), _) => SearchBarEvent::Step(direction(input)),
                (_, Some("f")) if input.modifiers.ctrl => SearchBarEvent::Reopened,
                (_, Some("g")) if input.modifiers.ctrl => SearchBarEvent::LineWanted,
                _ => return None,
            };
            let act = act.clone();
            Some(Box::new(move |host: &mut H| act(host, event.clone())) as KeyAction<H>)
        }
    };
    bar_of(content, keys).key(bar.focus_request)
}

/// 按着 Shift 往回找。
fn direction(input: &KeyInput) -> SearchDirection {
    match input.modifiers.shift {
        true => SearchDirection::Backward,
        false => SearchDirection::Forward,
    }
}

fn bar_of<H: 'static>(
    content: Stack<H>,
    keys: impl Fn(&KeyInput) -> Option<KeyAction<H>> + 'static,
) -> Element<H> {
    let bar = container(content.gap(6.0).align(Align::Center))
        .padding(Edges::symmetric(4.0, 8.0))
        .width(fill());
    shortcuts(bar, keys).into()
}

/// 条里的输入框：一打开就拿键盘焦点，原来的字全选。
fn bar_input<H: 'static>(value: String, placeholder: String) -> TextInput<H> {
    let length = value.len();
    text_input(value)
        .placeholder(placeholder)
        .autofocus()
        .select_on_focus(0..length)
        .width(fill())
}

/// 交一条查找的消息。
fn send<H: PreviewHost>(event: FindEvent) -> impl Fn(&mut H) + 'static {
    move |host: &mut H| {
        host.dispatch_preview(PreviewMessage::TextViewer(TextViewerEvent::Find(
            event.clone(),
        )))
    }
}

/// 条开着时的条；没开时 None。
pub(crate) fn find_bar<H: PreviewHost>(
    host: &H,
    document: &TextPreviewDocument,
) -> Option<Element<H>> {
    let focus_request = host.preview_engine().find_focus_request;
    let input = match document.find_bar()? {
        FindBar::Search => {
            let summary = document.search_summary();
            let bar = SearchBar {
                query: document.search_query().clone(),
                status: summary_label(summary),
                found: summary.is_some(),
                focus_request,
            };
            let symbol = |symbol| host.symbol(symbol);
            return Some(search_bar(bar, symbol, |host: &mut H, event| {
                let event = match event {
                    SearchBarEvent::Typed(text) => FindEvent::QueryChanged(text),
                    SearchBarEvent::CaseToggled => FindEvent::CaseToggled,
                    SearchBarEvent::Step(direction) => FindEvent::Step(direction),
                    SearchBarEvent::Reopened => FindEvent::OpenSearch { seed: None },
                    SearchBarEvent::LineWanted => FindEvent::OpenGoto,
                    SearchBarEvent::Closed => FindEvent::Close,
                };
                send(event)(host);
            }));
        }
        FindBar::GotoLine { input } => input,
    };
    let keys = |input: &KeyInput| {
        let text = input.text.as_deref().map(str::to_ascii_lowercase);
        let event = match (input.key, text.as_deref()) {
            (Key::Enter, _) => FindEvent::GotoSubmitted,
            (Key::Function(3), _) => FindEvent::Step(direction(input)),
            (_, Some("f")) if input.modifiers.ctrl => FindEvent::OpenSearch { seed: None },
            (_, Some("g")) if input.modifiers.ctrl => FindEvent::OpenGoto,
            _ => return None,
        };
        Some(Box::new(send::<H>(event)) as KeyAction<H>)
    };
    Some(bar_of(goto_row(host, document, input), keys).key(focus_request))
}

fn goto_row<H: PreviewHost>(host: &H, document: &TextPreviewDocument, value: &str) -> Stack<H> {
    let placeholder = match document.line_count_status() {
        LineCountStatus::Done { total } => tr!("Line number (1–%1)", total),
        LineCountStatus::Counting { .. } => tr!("Line number (counting lines…)"),
    };
    let mut parts: Vec<Element<H>> = vec![
        text(tr!("Go to line")).size(TextSize::Caption).into(),
        bar_input(value.to_owned(), placeholder)
            .on_cancel(send::<H>(FindEvent::Close))
            .on_change(|host: &mut H, input| send(FindEvent::GotoInputChanged(input))(host))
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
    let close = icon_button(host.symbol(IconSymbol::Close));
    let close = close.on_press(send::<H>(FindEvent::Close));
    parts.push(tooltip(close, tr!("Close")).into());
    row(parts)
}

/// 分页文档的搜索条；没开时 None。文档还在读文字层时数字那里说「正在读文档的文字」。
pub(crate) fn document_find_bar<H: PreviewHost>(
    host: &H,
    document: &PagedDocumentPreview,
) -> Option<Element<H>> {
    let search = document.search()?;
    let bar = SearchBar {
        query: SearchQuery {
            text: search.query.clone(),
            case_sensitive: search.case_sensitive,
        },
        status: match document.text_layer() {
            DocumentTextLayer::NotLoaded | DocumentTextLayer::Loading => {
                tr!("Reading the document's text…")
            }
            DocumentTextLayer::Failed(error) => error.clone(),
            DocumentTextLayer::Ready(_) => summary_label(document.search_summary()),
        },
        found: !search.matches.is_empty(),
        focus_request: host.preview_engine().find_focus_request,
    };
    let symbol = |symbol| host.symbol(symbol);
    Some(search_bar(bar, symbol, |host: &mut H, event| {
        let message = match event {
            SearchBarEvent::Typed(query) => DocumentTextMessage::QueryChanged(query),
            SearchBarEvent::CaseToggled => DocumentTextMessage::CaseToggled,
            SearchBarEvent::Step(direction) => DocumentTextMessage::Stepped(direction),
            // 文档没有跳行：Ctrl+G 也回到搜索框。
            SearchBarEvent::Reopened | SearchBarEvent::LineWanted => {
                DocumentTextMessage::SearchOpened
            }
            SearchBarEvent::Closed => DocumentTextMessage::SearchClosed,
        };
        host.dispatch_preview(PreviewMessage::DocumentPreview(
            DocumentPreviewMessage::Text(message),
        ));
    }))
}
