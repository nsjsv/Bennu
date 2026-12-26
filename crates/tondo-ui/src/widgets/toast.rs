//! 通知：窗口底部浮出一句话，可以带一个操作（撤销），停几秒自己收起；指针停在上面时不收，移开了从头停够。一行放不下
//! 就折行。

use std::rc::Rc;
use std::time::Duration;

use tondo::accesskit::{self, Live, Node, Role};
use tondo::{FontWeight, Painter, Paragraph, PointerButton, PointerShape, Rect, Spring, TextLine};

use super::jelly::BOUNCE;
use super::press::{hand, quantize, GLIDE};
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{
    access_rect, newer, AccessCx, Animation, Change, Event, EventCx, Layer, LayoutCx, PaintCx,
    Pressed, Status, Widget,
};

/// 显出来以后停多久，没另说时。
const LINGER: Duration = Duration::from_secs(3);
/// 最宽到哪：再宽，一行长得眼睛要来回扫。
const WIDEST: f32 = 640.0;
/// 离窗口两边至少隔多远，和离底边一样。
const MARGIN: f32 = 24.0;
const PADDING: f32 = 16.0;
const PADDING_VERTICAL: f32 = 12.5;
/// 话和操作之间隔多远。
const ACTION_GAP: f32 = 20.0;
/// 从下面升上来多远。
const RISE: f32 = 18.0;
const SHADOW_SIGMA: f32 = 10.0;
const SHADOW_OFFSET: f32 = 3.0;

type Action<S> = Rc<dyn Fn(&mut S)>;

pub struct Toast<S: 'static> {
    message: String,
    action: Option<(String, Action<S>)>,
    on_timeout: Option<Action<S>>,
    visible: bool,
    shaped: Option<Shaped>,
    shown: Spring,
    painted: i32,
    linger: Duration,
    /// 第几句：换了就从头停够。
    occurrence: u64,
    /// 这一句已经定了收起的时间。
    timed: bool,
    /// 指针停在上面：到时间也不收。
    hovered: bool,
    /// 指针停在操作那几个字上。
    over_action: bool,
}

struct Shaped {
    /// 排的时候的字号、最宽能到哪。
    fitting: (f32, f32),
    message: Paragraph,
    action: Option<TextLine>,
}

/// 窗口底部的通知。`visible` 变成真时升上来，停够了调 `on_timeout`（应用在里面把它设回
/// 假，它就落下去）。放在描述里哪儿都行，不占父控件的地方。
pub fn toast<S: 'static>(message: impl Into<String>, visible: bool) -> Toast<S> {
    let shown = f64::from(u8::from(visible));
    Toast {
        message: message.into(),
        action: None,
        on_timeout: None,
        visible,
        shaped: None,
        shown: Spring::new(shown, GLIDE),
        painted: quantize(shown),
        linger: LINGER,
        occurrence: 0,
        timed: false,
        hovered: false,
        over_action: false,
    }
}

impl<S: 'static> Toast<S> {
    /// 右边的操作（「撤销」），点了做什么。
    pub fn action(mut self, label: impl Into<String>, action: impl Fn(&mut S) + 'static) -> Self {
        self.action = Some((label.into(), Rc::new(action)));
        self
    }

    /// 停够了时做什么：一般是把显示它的状态设回假。
    pub fn on_timeout(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_timeout = Some(Rc::new(action));
        self
    }

    /// 停多久：要读一会儿的话停久一点。
    pub fn linger(mut self, linger: Duration) -> Self {
        self.linger = linger;
        self
    }

    /// 这是第几句。还没收起时又来一句（哪怕字一样），换个数就从头停够。
    pub fn occurrence(mut self, occurrence: u64) -> Self {
        self.occurrence = occurrence;
        self
    }

    /// 完全落下去了：不占地方，指针穿过去。
    fn hidden(&self) -> bool {
        !self.visible && self.painted <= 0
    }

    /// 操作那几个字在哪（物理像素）。
    fn action_rect(&self, bounds: Rect, scale: f32) -> Option<Rect> {
        let action = self.shaped.as_ref()?.action.as_ref()?;
        let padding = (PADDING * scale).round() as i32;
        let width = action.width().ceil() as i32 + 2 * padding;
        Some(Rect::new(
            bounds.right() - width,
            bounds.y,
            width,
            bounds.height,
        ))
    }

    fn on_action(&self, cx: &EventCx<'_, S>, x: f64, y: f64) -> bool {
        self.action_rect(cx.bounds(), cx.scale())
            .is_some_and(|rect| rect.contains(x, y))
    }
}

impl<S: 'static> Widget<S> for Toast<S> {
    /// 冒出来时读屏软件马上念（不打断正在念的）；带的按钮（撤销）是自己画的一块。
    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<Node> {
        if !self.visible {
            return None;
        }
        let mut node = Node::new(Role::Status);
        node.set_live(Live::Polite);
        node.set_label(self.message.as_str());
        Some(node)
    }

    fn accessible_parts(&self, cx: &AccessCx<'_, S>) -> Vec<Node> {
        let Some((label, _)) = self.action.as_ref().filter(|_| self.visible) else {
            return Vec::new();
        };
        let mut button = Node::new(Role::Button);
        button.set_label(label.as_str());
        button.add_action(accesskit::Action::Click);
        if let Some(area) = self.action_rect(cx.bounds(), cx.scale()) {
            button.set_bounds(access_rect(area));
        }
        vec![button]
    }
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Toast<S> = newer(newer_widget);
        let label = |toast: &Toast<S>| toast.action.as_ref().map(|(label, _)| label.clone());
        let mut change = Change::NONE;
        if self.message != incoming.message || label(self) != label(&incoming) {
            self.shaped = None;
            change |= Change::LAYOUT | Change::PAINT;
        }
        if self.visible != incoming.visible {
            // 升上来冲过一点再落回；收起时平滑落下去，冲过头也看不见（已经透明了），白白多画几帧。
            self.shown
                .retune(if incoming.visible { BOUNCE } else { GLIDE });
            self.shown.set_target(f64::from(u8::from(incoming.visible)));
            self.timed = false;
            // 从完全落下去到升起来，尺寸从零变回来。
            change |= Change::ANIMATE | Change::LAYOUT;
        }
        if self.occurrence != incoming.occurrence {
            self.occurrence = incoming.occurrence;
            self.timed = false;
            change |= Change::ANIMATE;
        }
        self.linger = incoming.linger;
        self.message = incoming.message;
        self.action = incoming.action;
        self.on_timeout = incoming.on_timeout;
        self.visible = incoming.visible;
        change
    }

    fn layer(&self) -> Option<Layer> {
        Some(Layer::Notice)
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        if self.hidden() {
            return Extent::ZERO;
        }
        let size = cx.font_px(cx.theme().text.body);
        let (padding, gap) = (cx.px(2.0 * PADDING), cx.px(ACTION_GAP));
        let widest = cx
            .px(WIDEST)
            .min(constraints.max.width - cx.px(2.0 * MARGIN));
        let fitting = (size, widest);
        let beside = |action: &TextLine| action.width().ceil() + gap;
        if self
            .shaped
            .as_ref()
            .is_none_or(|shaped| shaped.fitting != fitting)
        {
            let text = cx.text();
            let action = self
                .action
                .as_ref()
                .map(|(label, _)| text.line(label, size, FontWeight::Medium));
            // 再窄一行也排得下一个字。
            let room = (widest - padding - action.as_ref().map_or(0.0, beside)).max(size);
            let mut message = text.paragraph(&self.message, size, FontWeight::Regular, Some(room));
            message.hug(text);
            self.shaped = Some(Shaped {
                fitting,
                message,
                action,
            });
        }
        let shaped = self.shaped.as_ref().expect("刚排好");
        let beside = shaped.action.as_ref().map_or(0.0, beside);
        constraints.fit(
            Frame::default(),
            Extent::new(
                shaped.message.width().ceil() + beside + padding,
                shaped.message.height() + cx.px(2.0 * PADDING_VERTICAL),
            ),
            cx.scale(),
        )
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let Some(Shaped {
            message, action, ..
        }) = &self.shaped
        else {
            return;
        };
        let shown = self.painted as f32 / 4096.0;
        let alpha = shown.clamp(0.0, 1.0);
        if alpha <= 0.0 {
            return;
        }
        let palette = &cx.theme.palette;
        let rect = cx
            .bounds
            .translate(0, ((1.0 - shown) * cx.px(RISE)).round() as i32);
        let radius = cx.px(cx.theme.radius.popover);
        let shadow = palette.shadow.with_alpha(palette.shadow.a * alpha);
        painter.draw_shadow(
            rect,
            cx.px(SHADOW_OFFSET).round() as i32,
            radius,
            cx.px(SHADOW_SIGMA),
            shadow,
        );
        painter.fill_rounded_rect(rect, radius, palette.inverse.with_alpha(alpha));
        let padding = cx.px(PADDING).round() as i32;
        let y = rect.y + ((rect.height as f32 - message.height()) / 2.0).round() as i32;
        let ink = palette.on_inverse.with_alpha(alpha);
        message.draw(painter, cx.text, (rect.x + padding, y), ink);
        if let Some(action) = action {
            // 「撤销」和正文同一个墨色，靠加粗、靠右认出来：界面不带颜色。
            let x = rect.right() - padding - action.width().ceil() as i32;
            let y = rect.y + ((rect.height as f32 - action.height()) / 2.0).round() as i32;
            action.draw(painter, cx.text, x, y, ink);
        }
    }

    fn reach(&self) -> f32 {
        RISE + 3.0 * SHADOW_SIGMA + SHADOW_OFFSET + 1.0
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        match *event {
            Event::Activate(Pressed::Part(0)) => {
                if let Some((_, action)) = self.action.clone() {
                    cx.update(|app| action(app));
                }
                Status::Handled
            }
            Event::Hovered(hovered) => {
                self.hovered = hovered;
                if self.visible && self.timed && !hovered {
                    cx.wake_after(self.linger);
                }
                Status::Ignored
            }
            Event::Wake if self.visible && !self.hovered => {
                if let Some(timeout) = self.on_timeout.clone() {
                    cx.update(|app| timeout(app));
                }
                Status::Handled
            }
            Event::PointerMoved { x, y } => {
                self.over_action = self.on_action(cx, x, y);
                Status::Ignored
            }
            Event::PointerPressed {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                let hit = self.on_action(cx, x, y);
                if let (true, Some((_, action))) = (hit, self.action.clone()) {
                    cx.update(|app| action(app));
                }
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }

    fn pointer_shape(&self) -> PointerShape {
        hand(self.over_action)
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.shown.step(seconds);
        let shown = quantize(self.shown.value());
        let was_hidden = self.hidden();
        let mut change = Change::paint_if(&self.painted, &shown);
        self.painted = shown;
        if self.hidden() != was_hidden {
            change |= Change::LAYOUT;
        }
        let settled = self.shown.is_settled();
        // 升稳了才开始计时：停留的时间从看得清那一刻算。
        let wake = (settled && self.visible && !self.timed).then_some(self.linger);
        self.timed |= wake.is_some();
        Animation {
            change,
            running: !settled,
            wake,
            ..Animation::IDLE
        }
    }
}

crate::into_element!(generic Toast);
