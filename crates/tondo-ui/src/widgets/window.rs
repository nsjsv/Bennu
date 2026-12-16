//! 自己画的标题栏：按住拖窗口，双击最大化、还原，右键弹出窗口管理器的窗口菜单；最小化、最大化、关闭按钮。

use super::icon::{icon_button, Icon, IconButton, Press};
use crate::element::Element;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{newer, Change, Children, Event, EventCx, LayoutCx, Status, Widget};
use crate::widgets::press::Clicks;
use tondo::PointerButton;

/// 按下以后挪出这么远（逻辑像素）才拖窗口：按下就交给窗口管理器的话，双击的第二下可能被它吃掉，点一下
/// 也要经它一趟。
const DRAG_THRESHOLD: f64 = 8.0;

pub struct DragWindow<S: 'static> {
    content: Option<Element<S>>,
    content_frame: Frame,
    /// 按着的地方（物理像素），还没挪出拖动的距离。
    pressed_at: Option<(f64, f64)>,
    clicks: Clicks,
}

/// `content` 里没被别的控件接走的地方（标题栏的空白）：按住拖窗口，双击最大化、还原，右键弹出窗口
/// 管理器的窗口菜单。
pub fn drag_window<S: 'static>(content: impl Into<Element<S>>) -> DragWindow<S> {
    DragWindow {
        content: Some(content.into()),
        content_frame: Frame::default(),
        pressed_at: None,
        clicks: Clicks::default(),
    }
}

impl<S: 'static> Widget<S> for DragWindow<S> {
    /// 只摆子控件，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: DragWindow<S> = newer(newer_widget);
        self.content = incoming.content;
        Change::NONE
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let content = self.content.take().expect("每份新描述都带着内容");
        self.content_frame = content.widget.frame();
        Children::New(vec![content])
    }

    fn frame(&self) -> Frame {
        self.content_frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let content = cx.children()[0];
        let size = cx.measure(content, constraints);
        cx.place(content, 0.0, 0.0);
        size
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        match *event {
            Event::PointerPressed {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                self.pressed_at = None;
                match self.clicks.press(cx, x, y) {
                    2 if cx.window_state().can_maximize => cx.toggle_maximized(),
                    _ => {
                        self.pressed_at = Some((x, y));
                        cx.capture_pointer();
                    }
                }
                Status::Handled
            }
            Event::PointerPressed {
                x,
                y,
                button: PointerButton::Secondary,
            } if cx.window_state().has_menu => {
                cx.show_window_menu(x, y);
                Status::Handled
            }
            Event::PointerMoved { x, y } => {
                let Some((from_x, from_y)) = self.pressed_at else {
                    return Status::Ignored;
                };
                let reach = DRAG_THRESHOLD * f64::from(cx.scale());
                if (x - from_x).hypot(y - from_y) >= reach {
                    self.pressed_at = None;
                    cx.begin_window_move();
                }
                Status::Handled
            }
            Event::PointerReleased {
                button: PointerButton::Primary,
                ..
            } => {
                self.pressed_at = None;
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }
}

crate::into_element!(generic DragWindow);

/// 自己画的标题栏上的按钮。窗口管理器做不了的（[`tondo::WindowState::can_minimize`] 这些）应用别放。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowButton {
    Minimize,
    /// 没最大化时放这个，最大化了放 [`WindowButton::Restore`]（照应用存下的 [`crate::App::window_state`]）。
    /// 两个按下去都照窗口管理器最新给的状态最大化或还原。
    Maximize,
    Restore,
    /// 关窗口：和窗口管理器的关闭一样交给 [`crate::App::close`]。
    Close,
}

/// 标题栏上的一个按钮。没有字：名字由外面包着的悬停提示给。
pub fn window_button<S: 'static>(button: WindowButton) -> IconButton<S> {
    match button {
        WindowButton::Minimize => icon_button(Icon::Minimize).pressing(Press::Minimize),
        WindowButton::Maximize => icon_button(Icon::Maximize).pressing(Press::ToggleMaximized),
        WindowButton::Restore => icon_button(Icon::Restore).pressing(Press::ToggleMaximized),
        WindowButton::Close => icon_button(Icon::Close)
            .danger()
            .pressing(Press::CloseWindow),
    }
}
