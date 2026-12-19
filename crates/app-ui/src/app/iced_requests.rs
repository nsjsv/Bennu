//! iced 外壳怎么做 [`UiRequest`]：输入框、滚动区换成 iced 的控件编号，再交给 iced 的操作。主窗口搬到 Tondo、
//! iced 删掉时这个文件一起删。

use futures::channel::oneshot;
use iced::advanced::widget as advanced_widget;
use iced::widget::operation;
use iced::widget::scrollable::AbsoluteOffset;
use iced::window;

use super::smooth_scroll::smooth_scroll_id;
use crate::ui_request::{
    ClipboardTarget, RendererInfo, ScrollArea, TextField, TextSelection, UiRequest, WindowRequest,
};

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
            answer(super::text_input_shortcuts::read_text_focus(), reply)
        }
        UiRequest::ReadFieldFocus { field, reply } => answer(
            advanced_widget::operate(super::windows::TextInputFocusCheck::new(field_id(&field))),
            reply,
        ),
        UiRequest::RevealColumns { pane, left, right } => {
            advanced_widget::operate(super::column_scroll::ColumnBrowserRevealColumn {
                target: crate::view::column_browser_scroll_id(pane).into(),
                column_left_x: left,
                column_right_x: right,
            })
        }
        UiRequest::MeasureDragTargets(reply) => answer(
            advanced_widget::operate(
                crate::file_drag_hit_test_bounds::FileDragHitTestBoundsOperation::default(),
            ),
            reply,
        ),
        UiRequest::ReadRendererInfo(reply) => answer(
            iced_runtime::system::information().map(|information| RendererInfo {
                backend: information.graphics_backend,
                adapter: information.graphics_adapter,
            }),
            reply,
        ),
        UiRequest::OpenMainWindow {
            window,
            look,
            opened,
        } => {
            let settings = super::windows::main_window_settings(crate::app_icon::window_icon(look));
            answer(
                iced_runtime::task::oneshot(|channel| {
                    iced_runtime::Action::Window(iced_runtime::window::Action::Open(
                        window, settings, channel,
                    ))
                })
                .map(|_| ()),
                opened,
            )
        }
        UiRequest::Window { window, request } => window_into_iced(window, request),
        UiRequest::Exit => iced::exit(),
        UiRequest::Preview(request) => bennu_preview::task::request_into_iced(request),
    }
}

fn window_into_iced<T: Send + 'static>(id: window::Id, request: WindowRequest) -> iced::Task<T> {
    match request {
        WindowRequest::Minimize => window::minimize(id, true),
        WindowRequest::ToggleMaximized => window::toggle_maximize(id),
        WindowRequest::ReadMaximized(reply) => answer(window::is_maximized(id), reply),
        WindowRequest::Drag => window::drag(id),
        WindowRequest::DragResize(direction) => window::drag_resize(id, direction),
        WindowRequest::SetFullscreen(fullscreen) => window::set_mode(
            id,
            if fullscreen {
                window::Mode::Fullscreen
            } else {
                window::Mode::Windowed
            },
        ),
        WindowRequest::GainFocus => window::gain_focus(id),
        WindowRequest::Close => window::close(id),
        WindowRequest::Resize { width, height } => {
            window::resize(id, iced::Size::new(width, height))
        }
        WindowRequest::ReadSize(reply) => answer(
            window::size(id).map(|size| (size.width, size.height)),
            reply,
        ),
        WindowRequest::ReadScaleFactor(reply) => answer(window::scale_factor(id), reply),
        WindowRequest::ReadMonitorSize(reply) => answer(
            window::monitor_size(id).map(|size| size.map(|size| (size.width, size.height))),
            reply,
        ),
        WindowRequest::SetIcon(look) => window::set_icon(
            id,
            crate::app_icon::window_icon(look).expect("状态机换图标前已经解出过同一张"),
        ),
        WindowRequest::ReadWaylandDndHandle(reply) => answer(
            window::run(id, crate::commands::wayland_dnd_window_handle),
            reply,
        ),
        WindowRequest::ReadX11DndHandle(reply) => answer(
            window::run(id, crate::commands::x11_dnd_window_handle),
            reply,
        ),
    }
}

/// 跑 iced 的这一问，答案交给回话。
fn answer<A: Send + 'static, T: Send + 'static>(
    question: iced::Task<A>,
    reply: oneshot::Sender<A>,
) -> iced::Task<T> {
    let mut reply = Some(reply);
    question.then(move |value| {
        // 问的那件活已经被丢掉时没人收，不用管。
        if let Some(reply) = reply.take() {
            let _ = reply.send(value);
        }
        iced::Task::none()
    })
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
