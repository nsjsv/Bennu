//! 接一块地方上的指针手势交给应用：按下、按着拖、松开、右键、滚轮、双击、离开、按下以后按的键，还有这块多大（放大看图时要知道
//! 整张图放进来是多大、能拖多远）。位置都是相对这块左上角的逻辑像素（`.in_window()` 时按窗口左上角）。里面的控件
//! 先收到事件，没用掉的才到这里。
//!
//! 指针在上面是能抓着拖的样子，按着时是抓着的样子。

use std::rc::Rc;

use tondo::{KeyInput, PointerButton, PointerShape, ScrollDelta};

use super::press::Clicks;
use crate::element::Element;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{newer, Animation, Change, Children, Event, EventCx, LayoutCx, Status, Widget};

/// 滚了多少：往上（往前推滚轮、两指往上）是正的。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wheel {
    /// 滚轮转了几格，高精度滚轮有小数。
    Steps(f32),
    /// 触控板上手指拖了多远（逻辑像素）。
    Distance(f32),
}

type At<S> = Rc<dyn Fn(&mut S, f32, f32)>;
type Plain<S> = Rc<dyn Fn(&mut S)>;
type Scrolled<S> = Rc<dyn Fn(&mut S, Wheel, f32, f32)>;
/// 这个键要不要、要了做什么。
pub type KeyAction<S> = Box<dyn FnOnce(&mut S)>;
type Keys<S> = Rc<dyn Fn(&KeyInput) -> Option<KeyAction<S>>>;

pub struct Gestures<S: 'static> {
    content: Option<Element<S>>,
    content_frame: Frame,
    on_press: Option<At<S>>,
    on_drag: Option<At<S>>,
    on_secondary_press: Option<At<S>>,
    on_release: Option<Plain<S>>,
    on_wheel: Option<Scrolled<S>>,
    /// 只接按着 Ctrl 转的滚轮。
    wheel_needs_ctrl: bool,
    /// 位置报窗口里的，不报相对这块的。
    in_window: bool,
    /// 按住拖着的是要放到别处的东西（[`EventCx::carry`]）。
    carries: bool,
    on_double_click: Option<At<S>>,
    on_leave: Option<Plain<S>>,
    on_size: Option<At<S>>,
    on_key: Option<Keys<S>>,
    pressed: bool,
    clicks: Clicks,
    /// 排出来多大（逻辑像素），和已经告诉应用的那个。
    size: (f32, f32),
    told: Option<(f32, f32)>,
}

/// 接 `content` 上的手势。
pub fn gestures<S: 'static>(content: impl Into<Element<S>>) -> Gestures<S> {
    let content = content.into();
    // 这就记下：外面再包一层的（不挡指针的那层）要照它占地方，等不到交出子控件。
    let content_frame = content.widget.frame();
    Gestures {
        content: Some(content),
        content_frame,
        on_press: None,
        on_drag: None,
        on_secondary_press: None,
        on_release: None,
        on_wheel: None,
        wheel_needs_ctrl: false,
        in_window: false,
        carries: false,
        on_double_click: None,
        on_leave: None,
        on_size: None,
        on_key: None,
        pressed: false,
        clicks: Clicks::default(),
        size: (0.0, 0.0),
        told: None,
    }
}

impl<S: 'static> Gestures<S> {
    /// 按下主键，按在哪。
    pub fn on_press(mut self, action: impl Fn(&mut S, f32, f32) + 'static) -> Self {
        self.on_press = Some(Rc::new(action));
        self
    }

    /// 按着拖到了哪（出了这块也接着报）。
    pub fn on_drag(mut self, action: impl Fn(&mut S, f32, f32) + 'static) -> Self {
        self.on_drag = Some(Rc::new(action));
        self
    }

    pub fn on_release(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_release = Some(Rc::new(action));
        self
    }

    /// 滚了多少，指针在哪。
    pub fn on_wheel(mut self, action: impl Fn(&mut S, Wheel, f32, f32) + 'static) -> Self {
        self.on_wheel = Some(Rc::new(action));
        self
    }

    /// 滚轮只在按着 Ctrl 时接（放大缩小、换疏密），没按的照常往外交：里面的滚动区按着 Ctrl 不滚，交到这里。
    pub fn wheel_needs_ctrl(mut self) -> Self {
        self.wheel_needs_ctrl = true;
        self
    }

    /// 报的位置都按窗口左上角算（逻辑像素），不按这块：按下以后拖到窗口别处，应用按窗口里的位置认落在哪（标签
    /// 拖出去分屏）。
    pub fn in_window(mut self) -> Self {
        self.in_window = true;
        self
    }

    /// 按着拖的是要放到别处的东西：指针经过的 [`crate::drop_row`] 报它落在哪（编辑工具栏时从面板拖起一项）。
    pub fn carries(mut self) -> Self {
        self.carries = true;
        self
    }

    /// 按下右键，按在哪。
    pub fn on_secondary_press(mut self, action: impl Fn(&mut S, f32, f32) + 'static) -> Self {
        self.on_secondary_press = Some(Rc::new(action));
        self
    }

    /// 连着点了两下，第二下按在哪（第一下照常报按下）。
    pub fn on_double_click(mut self, action: impl Fn(&mut S, f32, f32) + 'static) -> Self {
        self.on_double_click = Some(Rc::new(action));
        self
    }

    /// 指针出去了（按着拖时不算）。
    pub fn on_leave(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_leave = Some(Rc::new(action));
        self
    }

    /// 这块多大（逻辑像素）：第一次排好、以后变了时报。
    pub fn on_size(mut self, action: impl Fn(&mut S, f32, f32) + 'static) -> Self {
        self.on_size = Some(Rc::new(action));
        self
    }

    /// 按下以后拿键盘焦点，按的键先问它：要就交回要做的事，不要的接着往外交（放大看图时按 +、-、0、1）。
    pub fn on_key(mut self, keys: impl Fn(&KeyInput) -> Option<KeyAction<S>> + 'static) -> Self {
        self.on_key = Some(Rc::new(keys));
        self
    }

    fn local<T>(&self, cx: &EventCx<'_, T>, x: f64, y: f64) -> (f32, f32) {
        let scale = f64::from(cx.scale());
        if self.in_window {
            return ((x / scale) as f32, (y / scale) as f32);
        }
        let bounds = cx.bounds();
        (
            ((x - f64::from(bounds.x)) / scale) as f32,
            ((y - f64::from(bounds.y)) / scale) as f32,
        )
    }

    fn untold(&self) -> bool {
        self.on_size.is_some() && self.told != Some(self.size)
    }
}

impl<S: 'static> Widget<S> for Gestures<S> {
    /// 只摆子控件，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Gestures<S> = newer(newer_widget);
        self.content = incoming.content;
        self.on_press = incoming.on_press;
        self.on_drag = incoming.on_drag;
        self.on_secondary_press = incoming.on_secondary_press;
        self.on_release = incoming.on_release;
        self.on_wheel = incoming.on_wheel;
        self.wheel_needs_ctrl = incoming.wheel_needs_ctrl;
        self.in_window = incoming.in_window;
        self.carries = incoming.carries;
        self.on_double_click = incoming.on_double_click;
        self.on_leave = incoming.on_leave;
        self.on_size = incoming.on_size;
        self.on_key = incoming.on_key;
        Change::NONE
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        match self.content.take() {
            Some(content) => {
                self.content_frame = content.widget.frame();
                Children::New(vec![content])
            }
            None => Children::Keep,
        }
    }

    fn frame(&self) -> Frame {
        self.content_frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let Some(&content) = cx.children().first() else {
            return constraints.min;
        };
        let extent = cx.measure(content, constraints);
        cx.place(content, 0.0, 0.0);
        let scale = cx.scale();
        self.size = (extent.width / scale, extent.height / scale);
        if self.untold() {
            // 排版时改不了应用：下一步动画时要一个叫醒，在事件里告诉它。
            cx.animate();
        }
        extent
    }

    fn animate(&mut self, _seconds: f64) -> Animation {
        Animation {
            wake: self.untold().then_some(std::time::Duration::ZERO),
            ..Animation::IDLE
        }
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        match *event {
            Event::Wake => {
                if let (true, Some(action)) = (self.untold(), self.on_size.clone()) {
                    let (width, height) = self.size;
                    self.told = Some(self.size);
                    cx.update(|app| action(app, width, height));
                }
                Status::Ignored
            }
            Event::PointerPressed {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                let (local_x, local_y) = self.local(cx, x, y);
                let clicks = self.clicks.press(cx, x, y);
                self.pressed = true;
                cx.capture_pointer();
                if self.carries {
                    cx.carry();
                }
                if self.on_key.is_some() {
                    cx.request_focus();
                }
                if let Some(action) = self.on_press.clone() {
                    cx.update(|app| action(app, local_x, local_y));
                }
                if let (2, Some(action)) = (clicks, self.on_double_click.clone()) {
                    cx.update(|app| action(app, local_x, local_y));
                }
                Status::Handled
            }
            Event::PointerPressed {
                x,
                y,
                button: PointerButton::Secondary,
            } => {
                let Some(action) = self.on_secondary_press.clone() else {
                    return Status::Ignored;
                };
                let (local_x, local_y) = self.local(cx, x, y);
                cx.update(|app| action(app, local_x, local_y));
                Status::Handled
            }
            Event::PointerMoved { x, y } if self.pressed => {
                let (local_x, local_y) = self.local(cx, x, y);
                if let Some(action) = self.on_drag.clone() {
                    cx.update(|app| action(app, local_x, local_y));
                }
                Status::Handled
            }
            Event::PointerReleased {
                button: PointerButton::Primary,
                ..
            } if self.pressed => {
                self.pressed = false;
                if let Some(action) = self.on_release.clone() {
                    cx.update(|app| action(app));
                }
                Status::Handled
            }
            Event::Scroll { x, y, delta, .. } => {
                let wanted = !self.wheel_needs_ctrl || cx.modifiers().ctrl;
                let Some(action) = self.on_wheel.clone().filter(|_| wanted) else {
                    return Status::Ignored;
                };
                let wheel = match delta {
                    ScrollDelta::Steps(steps) => Wheel::Steps(-steps as f32),
                    ScrollDelta::Pixels(pixels) => {
                        Wheel::Distance((-pixels / f64::from(cx.scale())) as f32)
                    }
                    ScrollDelta::Released => return Status::Handled,
                };
                let (local_x, local_y) = self.local(cx, x, y);
                cx.update(|app| action(app, wheel, local_x, local_y));
                Status::Handled
            }
            Event::Key(ref input) => {
                let Some(action) = self.on_key.as_ref().and_then(|keys| keys(input)) else {
                    return Status::Ignored;
                };
                cx.update(action);
                Status::Handled
            }
            Event::Hovered(false) if !self.pressed => {
                if let Some(action) = self.on_leave.clone() {
                    cx.update(|app| action(app));
                }
                Status::Ignored
            }
            _ => Status::Ignored,
        }
    }

    fn focusable(&self) -> bool {
        self.on_key.is_some()
    }

    /// 能拖的才是手形；只接点按、滚轮、按键的（视频画面、整块媒体）是普通箭头。
    fn pointer_shape(&self) -> PointerShape {
        match (self.on_drag.is_some(), self.pressed) {
            (false, _) => PointerShape::Default,
            (true, true) => PointerShape::Grabbing,
            (true, false) => PointerShape::Grab,
        }
    }
}

crate::into_element!(generic Gestures);
