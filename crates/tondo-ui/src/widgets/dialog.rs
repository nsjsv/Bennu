//! 对话框（删除确认、重名冲突、属性）：盖在窗口上的一层，背后整窗压暗，中间一张卡片弹出来。开着
//! 时点、按键都只到框里：指针落不到背后，Tab 只在框里转，Esc 调 `on_dismiss`，回车调 `on_confirm`；
//! 关了焦点回到原来那里（这些由框架按 [`Layer::Dialog`] 管）。框里的字、按钮、输入框由应用拼。
//!
//! 压暗和卡片一起淡入、一起淡出，卡片同时从下面滑几个像素到位（[`Appear`]）。

use std::rc::Rc;

use tondo::accesskit::{Node, Role};
use tondo::{Key, KeyInput, Painter};

use super::appear::{Appear, Appearance};
use super::gestures::KeyAction;
use crate::element::Element;
use crate::theme::Tone;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{
    newer, AccessCx, Animation, Change, Children, Event, EventCx, Layer, LayoutCx, Overflow,
    PaintCx, Status, Widget,
};

/// 卡片默认多宽、里面留多少边、离窗口边至少多远（逻辑像素）。
const WIDTH: f32 = 400.0;
const PADDING: f32 = 24.0;
const MARGIN: f32 = 24.0;
const SHADOW_SIGMA: f32 = 16.0;
const SHADOW_OFFSET: f32 = 6.0;
/// 卡片出来时从下面滑多远（逻辑像素）。
const SLIDE: f32 = 12.0;

type Action<S> = Rc<dyn Fn(&mut S)>;
type Keys<S> = Rc<dyn Fn(&KeyInput) -> Option<KeyAction<S>>>;

pub struct Dialog<S: 'static> {
    open: bool,
    width: f32,
    /// 新描述带来的内容，交给树以后就空了。
    content: Option<Element<S>>,
    on_dismiss: Option<Action<S>>,
    on_confirm: Option<Action<S>>,
    keys: Option<Keys<S>>,
    appear: Appear,
    painted: Appearance,
    /// 关上、淡完了：不占地方、不画，里面的东西拿掉（里面的输入框不再能 Tab 到）。
    hidden: bool,
}

/// 有 `content`（卡片里的东西）时盖在窗口上的对话框，`None` 时关上。和 [`crate::toast`] 一样一直放在
/// 描述里（哪儿都行，不占父控件的地方）：关的时候还要淡出去，这时应用已经不再描述框里的东西（确认的是哪一个
/// 已经清掉了），卡片里留着原来那棵照原样淡掉。
pub fn dialog<S: 'static>(content: Option<Element<S>>) -> Dialog<S> {
    let open = content.is_some();
    let mut appear = Appear::hidden();
    if open {
        appear.come();
    }
    Dialog {
        open,
        width: WIDTH,
        content,
        on_dismiss: None,
        on_confirm: None,
        keys: None,
        appear,
        painted: Appearance::HIDDEN,
        hidden: !open,
    }
}

impl<S: 'static> Dialog<S> {
    /// 卡片多宽（逻辑像素），窗口窄了跟着窄。
    pub fn width(mut self, logical: f32) -> Self {
        self.width = logical;
        self
    }

    /// 按 Esc 时做什么：一般是关掉（把 `open` 设回假）。点背后不关，免得误点丢了填的东西。
    pub fn on_dismiss(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(action));
        self
    }

    /// 按回车时做什么：默认那个按钮（删除确认里的「删除」）做的事。
    pub fn on_confirm(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_confirm = Some(Rc::new(action));
        self
    }

    /// 框里的控件没用掉的键先问 `keys`：要就交回要做的事。框开着时应用的快捷键都不响，框自己的键（Ctrl+回车、
    /// 再按一次打开它的那个键）在这里接。
    pub fn on_key(mut self, keys: impl Fn(&KeyInput) -> Option<KeyAction<S>> + 'static) -> Self {
        self.keys = Some(Rc::new(keys));
        self
    }

    fn sheet(&self, content: Option<Element<S>>) -> Element<S> {
        Element::new(Sheet {
            content,
            width: self.width,
        })
    }
}

impl<S: 'static> Widget<S> for Dialog<S> {
    /// 收起来（还在淡出）的不念：里面的按钮已经按不到了。
    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<Node> {
        if !self.open {
            return None;
        }
        let mut node = Node::new(Role::Dialog);
        node.set_modal();
        Some(node)
    }
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Dialog<S> = newer(newer_widget);
        let mut change = Change::NONE;
        // 关上的描述里没有内容，也就没有它多宽：留着的那张卡片照原来的宽淡出去，不缩一下。
        if incoming.open {
            change |= Change::layout_if(&self.width, &incoming.width);
            self.width = incoming.width;
        }
        if incoming.open != self.open {
            if incoming.open {
                self.appear.come();
                self.hidden = false;
            } else {
                self.appear.leave();
            }
            change |= Change::ANIMATE | Change::LAYOUT;
        }
        self.open = incoming.open;
        self.content = incoming.content;
        self.on_dismiss = incoming.on_dismiss;
        self.on_confirm = incoming.on_confirm;
        self.keys = incoming.keys;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let content = self.content.take();
        if self.hidden {
            return Children::New(Vec::new());
        }
        Children::New(vec![self.sheet(content)])
    }

    fn frame(&self) -> Frame {
        Frame::default()
    }

    fn layer(&self) -> Option<Layer> {
        Some(Layer::Dialog { modal: self.open })
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        if self.hidden {
            if !cx.children().is_empty() {
                cx.set_children(Vec::new());
            }
            return Extent::ZERO;
        }
        let window = constraints.max;
        let sheet = cx.update_child(cx.children()[0], self.sheet(None));
        let size = cx.measure(sheet, Constraints::new(window.width, window.height));
        let slide = self.painted.offset(cx.px(SLIDE)) as f32;
        cx.place(
            sheet,
            ((window.width - size.width) / 2.0).round(),
            ((window.height - size.height) / 2.0).round() + slide,
        );
        cx.fade(sheet, self.painted.opacity());
        window
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let scrim = cx.theme.palette.scrim;
        let alpha = scrim.a * self.painted.opacity();
        painter.fill_rect(cx.bounds, scrim.with_alpha(alpha));
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        if !self.open {
            return Status::Ignored;
        }
        if let (Event::Key(input), Some(keys)) = (event, &self.keys) {
            if let Some(action) = keys(input) {
                cx.update(action);
                return Status::Handled;
            }
        }
        let action = match event {
            Event::Key(input) if input.key == Key::Escape => self.on_dismiss.clone(),
            Event::Key(input) if input.key == Key::Enter => self.on_confirm.clone(),
            Event::Key(_) => return Status::Ignored,
            // 框里的东西没接的指针、滚轮到此为止，落不到背后。
            _ => return Status::Handled,
        };
        if let Some(action) = action {
            cx.update(|app| action(app));
        }
        Status::Handled
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.appear.step(seconds);
        let look = self.appear.look();
        // 卡片的位置、浓淡在排版时给；背后的暗幕自己画，要整窗重画，只在它变了时画。
        let mut change = Change::layout_if(&self.painted, &look)
            | Change::paint_if(&self.painted.opacity(), &look.opacity());
        self.painted = look;
        let settled = self.appear.is_settled();
        if settled && !self.open && !self.hidden {
            self.hidden = true;
            change |= Change::LAYOUT | Change::PAINT;
        }
        Animation {
            change,
            running: !settled,
            ..Animation::IDLE
        }
    }
}

crate::into_element!(generic Dialog);

/// 卡片：圆角的浮起一块，里面的东西四周留边。
struct Sheet<S: 'static> {
    /// 头一份描述带着内容；排版时换样子的那几份不带，内容留着。
    content: Option<Element<S>>,
    width: f32,
}

impl<S: 'static> Widget<S> for Sheet<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Sheet<S> = newer(newer_widget);
        let change = Change::layout_if(&self.width, &incoming.width);
        self.width = incoming.width;
        self.content = incoming.content;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        match self.content.take() {
            Some(content) => Children::New(vec![content]),
            None => Children::Keep,
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let padding = cx.px(PADDING).round();
        let margin = cx.px(MARGIN);
        let width = cx
            .px(self.width)
            .min(constraints.max.width - 2.0 * margin)
            .max(0.0);
        let room = Constraints {
            min: Extent::new((width - 2.0 * padding).max(0.0), 0.0),
            max: Extent::new(
                (width - 2.0 * padding).max(0.0),
                (constraints.max.height - 2.0 * margin - 2.0 * padding).max(0.0),
            ),
        };
        let content = cx.children()[0];
        let measured = cx.measure(content, room);
        cx.place(content, padding, padding);
        Extent::new(width.round(), (measured.height + 2.0 * padding).round())
    }

    fn ground(&self) -> Option<Tone> {
        Some(Tone::Popover)
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let palette = &cx.theme.palette;
        let radius = cx.px(cx.theme.radius.card);
        painter.draw_shadow(
            cx.bounds,
            cx.px(SHADOW_OFFSET).round() as i32,
            radius,
            cx.px(SHADOW_SIGMA),
            palette.shadow,
        );
        painter.fill_rounded_rect(cx.bounds, radius, palette.popover);
    }

    fn reach(&self) -> f32 {
        3.0 * SHADOW_SIGMA + SHADOW_OFFSET + 1.0
    }

    fn overflow(&self) -> Overflow {
        Overflow::Clip
    }
}

crate::into_element!(generic Sheet);
