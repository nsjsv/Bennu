//! iced 外壳怎么做 [`UiRequest`]：输入框、滚动区换成 iced 的控件编号，再交给 iced 的操作。主窗口搬到 Tondo、
//! iced 删掉时这个文件一起删。

use iced::widget::operation;
use iced::widget::scrollable::AbsoluteOffset;

use super::smooth_scroll::smooth_scroll_id;
use crate::ui_request::{ClipboardTarget, ScrollArea, TextField, TextSelection, UiRequest};

pub(crate) fn into_iced<T: Send + 'static>(request: UiRequest) -> iced::Task<T> {
    match request {
        UiRequest::Focus { field, selection } => {
            let id = field_id(&field);
            let select = match selection {
                TextSelection::Keep => iced::Task::none(),
                TextSelection::All => operation::select_all(id.clone()),
                TextSelection::Range { start, end } => {
                    operation::select_range(id.clone(), start, end)
                }
            };
            operation::focus(id).chain(select)
        }
        UiRequest::MoveCursorToEnd(field) => operation::move_cursor_to_end(field_id(&field)),
        UiRequest::Iced(effect) => iced_runtime::task::effect(effect),
        UiRequest::ScrollTo { area, x, y } => {
            operation::scroll_to(area_id(&area), AbsoluteOffset { x, y })
        }
        UiRequest::ScrollBy { area, x, y } => {
            operation::scroll_by(area_id(&area), AbsoluteOffset { x, y })
        }
        UiRequest::WriteClipboard { target, text } => match target {
            ClipboardTarget::Standard => iced::clipboard::write(text),
            ClipboardTarget::Primary => iced::clipboard::write_primary(text),
        },
        UiRequest::ReadClipboard { target, reply } => {
            let read = match target {
                ClipboardTarget::Standard => iced::clipboard::read(),
                ClipboardTarget::Primary => iced::clipboard::read_primary(),
            };
            let mut reply = Some(reply);
            read.then(move |text| {
                // 要字的那件活已经被丢掉时没人收，不用管。
                if let Some(reply) = reply.take() {
                    let _ = reply.send(text);
                }
                iced::Task::none()
            })
        }
        UiRequest::MeasureDisplay(reply) => bennu_preview::task::iced_measure_display(reply),
        UiRequest::ReadPreviewFindFocus(reply) => {
            bennu_preview::text_find_bar::iced_find_input_focused(reply)
        }
        UiRequest::ReadTextFocus(reply) => {
            let mut reply = Some(reply);
            super::text_input_shortcuts::read_text_focus().then(move |focus| {
                // 问的那件活已经被丢掉时没人收，不用管。
                if let Some(reply) = reply.take() {
                    let _ = reply.send(focus);
                }
                iced::Task::none()
            })
        }
    }
}

fn area_id(area: &ScrollArea) -> iced::widget::Id {
    match area {
        ScrollArea::Smooth(region) => smooth_scroll_id(region),
        ScrollArea::Columns(pane) => crate::view::column_browser_scroll_id(*pane),
        ScrollArea::FolderTree => super::folder_tree::folder_tree_scroll_id(),
    }
}

fn field_id(field: &TextField) -> iced::widget::Id {
    match field {
        TextField::Search => crate::view::search_input_id(),
        TextField::SuperBox => super::super_box::super_box_input_id(),
        TextField::Rename => crate::view::rename_input_id(),
        TextField::Address(pane) => crate::view::address_input_id(*pane),
        TextField::TagEditor => super::tags::tag_editor_input_id(),
        TextField::BatchRenameName(source) => {
            crate::view::batch_rename_preview_name_input_id(source)
        }
        TextField::OpenWithQuery => super::open_with::open_with_query_input_id(),
        TextField::TerminalSearch => crate::terminal_panel::search::search_input_id(),
    }
}
