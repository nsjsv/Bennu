//! 正文里的键盘：滚动、全选、复制、搜索，和选中以后送到哪。

use tondo::{Key, KeyInput};
use tondo_ui::{Change, Status};

use crate::text_document::{
    ClipboardTarget, FindEvent, SearchDirection, TextJump, TextPosition, TextPreviewDocument,
    TextViewerEvent,
};
use crate::text_preview_viewer::selection_text;
use crate::text_view::TextViewChange;

use super::{Effects, State};

/// 搜索框里预先填上的选中文字最多多长。
const SEED_MAX_BYTES: usize = 200;
/// 翻一页翻看得见的这么多：留一截上一屏的，读着接得上。
const PAGE_SHARE: f32 = 0.9;

/// 选好了：写主选区（中键粘贴）。选到窗口外的交给引擎后台读；太大的不写，也不提示。
pub(super) fn publish_primary(
    state: &mut State,
    document: Option<&TextPreviewDocument>,
    effects: &mut Effects,
) {
    write_selection(state, document, effects, ClipboardTarget::Primary);
}

/// 把选中的写到剪贴板或主选区：全在窗口里的直接拼出来，有一头在窗口外的让引擎读。
pub(super) fn write_selection(
    state: &mut State,
    document: Option<&TextPreviewDocument>,
    effects: &mut Effects,
    target: ClipboardTarget,
) {
    let (Some((from, to)), Some(document)) = (state.selected(), document) else {
        return;
    };
    if !TextPreviewDocument::copy_fits(from, to) {
        match target {
            ClipboardTarget::Standard => state.outbox.push(TextViewerEvent::CopyRefused),
            // 一选就写的主选区不打扰人。
            ClipboardTarget::Primary => {}
        }
        return;
    }
    match selection_text(document, from, to) {
        Some(text) if text.is_empty() => {}
        Some(text) => match target {
            ClipboardTarget::Standard => effects.copy = Some(text),
            ClipboardTarget::Primary => effects.primary = Some(text),
        },
        None => state
            .outbox
            .push(TextViewerEvent::CopyRequested { from, to, target }),
    }
}

/// 拿着键盘焦点时按的键。用不上的交给外面（宿主关窗口的 Esc、切换文件的方向键）。
pub(super) fn key(
    state: &mut State,
    document: &TextPreviewDocument,
    input: &KeyInput,
    effects: &mut Effects,
) -> Status {
    let modifiers = input.modifiers;
    let text = input.text.as_deref().map(str::to_ascii_lowercase);
    let find = |event| TextViewerEvent::Find(event);
    let event = match (input.key, text.as_deref()) {
        (Key::Escape, _) => {
            if document.find_bar().is_some() {
                Some(find(FindEvent::Close))
            } else if state.selected().is_some() {
                state.anchor = state.cursor;
                effects.change |= Change::PAINT;
                return Status::Handled;
            } else {
                return Status::Ignored;
            }
        }
        (Key::Function(3), _) => Some(find(FindEvent::Step(if modifiers.shift {
            SearchDirection::Backward
        } else {
            SearchDirection::Forward
        }))),
        (_, Some("f")) if modifiers.ctrl => Some(find(FindEvent::OpenSearch {
            seed: seed(state, document),
        })),
        (_, Some("g")) if modifiers.ctrl => Some(find(FindEvent::OpenGoto)),
        (_, Some("=" | "+")) if modifiers.ctrl => {
            Some(TextViewerEvent::ChangeView(TextViewChange::ZoomIn))
        }
        (_, Some("-" | "_")) if modifiers.ctrl => {
            Some(TextViewerEvent::ChangeView(TextViewChange::ZoomOut))
        }
        (_, Some("0")) if modifiers.ctrl => {
            Some(TextViewerEvent::ChangeView(TextViewChange::ZoomReset))
        }
        (_, Some("z")) if modifiers.alt && !modifiers.ctrl => {
            Some(TextViewerEvent::ChangeView(TextViewChange::ToggleWrap))
        }
        (_, Some("c")) if modifiers.ctrl => {
            write_selection(state, Some(document), effects, ClipboardTarget::Standard);
            return Status::Handled;
        }
        (_, Some("a")) if modifiers.ctrl => {
            select_all(state, document, effects);
            return Status::Handled;
        }
        (Key::Home, _) => Some(TextViewerEvent::JumpRequested(TextJump::Start)),
        (Key::End, _) => Some(TextViewerEvent::JumpRequested(TextJump::End)),
        (Key::Up | Key::Down | Key::PageUp | Key::PageDown, _) => {
            let line = state.position.line_height;
            let page = state.position.viewport_height * PAGE_SHARE;
            let distance = match input.key {
                Key::Up => -line,
                Key::Down => line,
                Key::PageUp => -page,
                _ => page,
            };
            state.pending.0 += distance;
            effects.change |= Change::LAYOUT | Change::PAINT;
            return Status::Handled;
        }
        _ => None,
    };
    match event {
        Some(event) => {
            state.outbox.push(event);
            Status::Handled
        }
        None => Status::Ignored,
    }
}

/// 全选是从文件头到文件尾两个位置，不把整篇读进来。
pub(super) fn select_all(state: &mut State, document: &TextPreviewDocument, effects: &mut Effects) {
    state.anchor = Some(TextPosition { row: 0, column: 0 });
    state.cursor = Some(TextPosition {
        row: document.len(),
        column: 0,
    });
    publish_primary(state, Some(document), effects);
    // 重排一次：光标挪了要报给引擎。
    effects.change |= Change::LAYOUT | Change::PAINT;
}

/// 打开搜索时预先填上的：选区在一段之内、不太长时选的那几个字。
fn seed(state: &State, document: &TextPreviewDocument) -> Option<String> {
    let (from, to) = state.selected()?;
    if from.row != to.row {
        return None;
    }
    // 选区那一段可能已经滚出读进来的窗口了：那就不预先填。
    let index = document.row_index(from.row).ok()?;
    let text = &document.rows()[index].text;
    let low = text.floor_char_boundary(from.column);
    let high = text.floor_char_boundary(to.column);
    (high - low <= SEED_MAX_BYTES && low < high).then(|| text[low..high].to_owned())
}
