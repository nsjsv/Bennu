//! 能点的一行（文件、设置项）：指针移上去垫上悬停底（窗口那一块，浮层里自己画一层淡底），按下就做事。

use std::rc::Rc;

use tondo::{accesskit, Painter, PointerButton, Rect, Transfer};

use super::press::Pressable;
use crate::element::Element;
use crate::glow::Spot;
use crate::theme::Theme;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{
    newer, AccessCx, Animation, Change, Children, Event, EventCx, LayoutCx, PaintCx, Pressed,
    Status, Widget,
};

type Action<S> = Rc<dyn Fn(&mut S)>;
type Payload<S> = Rc<dyn Fn(&S) -> Transfer>;

/// 按下以后挪出这么远（逻辑像素）才算开始拖，手抖一下不算。
const DRAG_THRESHOLD: f64 = 6.0;

pub struct Item<S: 'static> {
    /// 新描述带来的内容，交给树以后就空了。
    content: Option<Element<S>>,
    content_frame: Frame,
    on_press: Option<Action<S>>,
    on_ctrl_press: Option<Action<S>>,
    on_middle_press: Option<Action<S>>,
    payload: Option<Payload<S>>,
    /// 按下的位置：挪远了就拖出去。
    pressed_at: Option<(f64, f64)>,
    /// 指针在上面、键盘焦点显着时的淡底（浮层里自己画）；整行不缩放，按下那一半不用。
    pressable: Pressable,
}

/// 把 `content` 变成能点的一行。按下（不等松开）就调 `on_press`：选文件要跟手。
pub fn item<S: 'static>(content: impl Into<Element<S>>) -> Item<S> {
    Item {
        content: Some(content.into()),
        content_frame: Frame::default(),
        on_press: None,
        on_ctrl_press: None,
        on_middle_press: None,
        payload: None,
        pressed_at: None,
        pressable: Pressable::new(),
    }
}

impl<S: 'static> Item<S> {
    pub fn on_press(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_press = Some(Rc::new(action));
        self
    }

    /// 按着 Ctrl 点（多选里加上、去掉这一项）：这时不做 `on_press` 的事。
    pub fn on_ctrl_press(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_ctrl_press = Some(Rc::new(action));
        self
    }

    /// 中键按下（在新标签里开、关掉这个标签）。
    pub fn on_middle_press(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_middle_press = Some(Rc::new(action));
        self
    }

    /// 能拖出去：按住挪开时拖 `payload` 给的东西（文件、文字）。
    pub fn drag(mut self, payload: impl Fn(&S) -> Transfer + 'static) -> Self {
        self.payload = Some(Rc::new(payload));
        self
    }
}

impl<S: 'static> Widget<S> for Item<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Item<S> = newer(newer_widget);
        self.content = incoming.content;
        self.on_press = incoming.on_press;
        self.on_ctrl_press = incoming.on_ctrl_press;
        self.on_middle_press = incoming.on_middle_press;
        self.payload = incoming.payload;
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
        // 撑满给的下限：列表给每行的是定死的尺寸，淡底要铺满整行。
        let size = cx.measure(content, constraints);
        let size = Extent::new(
            size.width.max(constraints.min.width),
            size.height.max(constraints.min.height),
        );
        cx.place(content, 0.0, 0.0);
        size
    }

    fn hover_spot(&self, bounds: Rect, scale: f32, theme: &Theme) -> Option<Spot> {
        self.on_press
            .as_ref()
            .map(|_| Spot::filling(hover_area(bounds, scale), theme.radius.row, scale))
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let alpha = self.pressable.hover_amount();
        if alpha == 0.0 || cx.glow_covers_hover() {
            return;
        }
        painter.fill_rounded_rect(
            hover_area(cx.bounds, cx.scale),
            cx.px(cx.theme.radius.row),
            cx.theme.palette.state_layer(0.07 * alpha),
        );
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        if let (
            Event::PointerPressed {
                button: PointerButton::Middle,
                ..
            },
            Some(middle),
        ) = (event, self.on_middle_press.clone())
        {
            cx.update(|app| middle(app));
            return Status::Handled;
        }
        let Some(action) = self.on_press.clone() else {
            return Status::Ignored;
        };
        match *event {
            Event::PointerPressed {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                let ctrl_action = self.on_ctrl_press.clone().filter(|_| cx.modifiers().ctrl);
                if let Some(ctrl_action) = ctrl_action {
                    cx.update(|app| ctrl_action(app));
                    return Status::Handled;
                }
                cx.update(|app| action(app));
                if self.payload.is_some() {
                    self.pressed_at = Some((x, y));
                    cx.capture_pointer();
                }
                Status::Handled
            }
            Event::PointerMoved { x, y } => {
                let (Some((from_x, from_y)), Some(payload)) =
                    (self.pressed_at, self.payload.clone())
                else {
                    return Status::Ignored;
                };
                let reach = DRAG_THRESHOLD * f64::from(cx.scale());
                if (x - from_x).abs() > reach || (y - from_y).abs() > reach {
                    self.pressed_at = None;
                    cx.start_drag(payload(cx.app()));
                }
                Status::Handled
            }
            Event::PointerReleased { .. } if self.pressed_at.is_some() => {
                self.pressed_at = None;
                Status::Handled
            }
            Event::Activate(Pressed::Itself) => {
                cx.update(|app| action(app));
                Status::Handled
            }
            Event::Hovered(inside) => {
                self.pressable.hover(inside);
                Status::Ignored
            }
            Event::ShowFocus(shown) => {
                self.pressable.show_focus(shown);
                Status::Ignored
            }
            _ => Status::Ignored,
        }
    }

    fn focusable(&self) -> bool {
        self.on_press.is_some()
    }

    /// 能点的读屏软件看到的是一个按钮，名字是里面的字（框架把下面读得出的挂在它下面）；不能点的只是一行字。
    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<accesskit::Node> {
        self.on_press.as_ref()?;
        let mut node = accesskit::Node::new(accesskit::Role::Button);
        node.add_action(accesskit::Action::Click);
        Some(node)
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.pressable.animate(seconds)
    }
}

crate::into_element!(generic Item);

/// 悬停底上下各缩进一像素：一行挨一行时两块底不连成一片。
fn hover_area(bounds: Rect, scale: f32) -> Rect {
    let inset = scale.round() as i32;
    Rect::new(
        bounds.x,
        bounds.y + inset,
        bounds.width,
        bounds.height - 2 * inset,
    )
}
