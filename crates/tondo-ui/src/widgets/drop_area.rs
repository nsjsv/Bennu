//! 能把文件拖进来的一块（文件管理器的文件区、标签）：拖着文件停在上面时接住，放下了把文件的地址和是不是自己
//! 拖出来的交给应用。里面的控件自己要的（输入框收文字）先给它们。

use std::rc::Rc;
use std::time::{Duration, Instant};

use tondo::{DragOrigin, Dropped, Painter, Spring, SpringParams, TransferKinds};

use super::content::Content;
use super::list::glow::paint_drop_target;
use super::press::quantize;
use crate::element::Element;
use crate::theme::Corner;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{
    newer, Animation, Change, Children, Event, EventCx, LayoutCx, PaintCx, Status, Widget,
};

type Takes<S> = Rc<dyn Fn(&S, DragOrigin) -> TransferKinds>;
type DropAction<S> = Rc<dyn Fn(&mut S, Dropped, DragOrigin)>;
type RestAction<S> = Rc<dyn Fn(&mut S)>;

/// 等着接的时候亮几成：看得出放得进来，又和停在上面分得开。
const AWAITING: f64 = 0.45;

/// 拖着文件在上面停多久算停住了（[`DropArea::on_rest`]）。
const REST: Duration = Duration::from_millis(500);

pub struct DropArea<S: 'static> {
    content: Content<S>,
    takes: Takes<S>,
    on_drop: DropAction<S>,
    /// 拖着文件停在上面时整块亮起来，按这个圆角（[`DropArea::lit`]）；不亮是 `None`。
    lit: Option<Corner>,
    /// 放得进这里的东西正在窗口里拖着，还没到这里（[`DropArea::awaiting`]）。
    awaiting: bool,
    /// 拖着的东西就停在上面。
    over: bool,
    /// 亮着的浓淡淡入淡出；画出来的（按 4096 取整）。
    shown: Spring,
    painted: i32,
    /// 拖着停住了做什么；从什么时候停在上面、停够了做过没有。
    on_rest: Option<RestAction<S>>,
    resting: Option<(Instant, bool)>,
}

/// 东西放在 `content` 上时调 `on_drop`。`takes` 说收谁拖来的哪几种，给的是内容（文件是 `file://` 地址，对方给的原样，应用自己
/// 解析）或者没收成的原因，和谁拖来的：自己拖出来的在自己里面挪（文件管理器直接移动），别的程序拖来的（先问移动
/// 还是复制）。
pub fn drop_area<S: 'static>(
    content: impl Into<Element<S>>,
    takes: impl Fn(&S, DragOrigin) -> TransferKinds + 'static,
    on_drop: impl Fn(&mut S, Dropped, DragOrigin) + 'static,
) -> DropArea<S> {
    DropArea {
        content: Content::new(content),
        takes: Rc::new(takes),
        on_drop: Rc::new(on_drop),
        lit: None,
        awaiting: false,
        over: false,
        shown: Spring::new(0.0, SpringParams::FADE),
        painted: 0,
        on_rest: None,
        resting: None,
    }
}

impl<S: 'static> DropArea<S> {
    /// 拖着文件停在上面时整块淡入放得进的样子（强调色的淡底围一圈边），圆角是 `corner`：小的一块（标签）这样
    /// 告诉人会放进它。文件区这种占满的一大块不亮，放进去的地方就是看着的地方。
    pub fn lit(mut self, corner: Corner) -> Self {
        self.lit = Some(corner);
        self
    }

    /// 放得进这里的东西正在窗口里拖着（[`crate::App::dragged_in`]）时先亮起几成，告诉人往这里放；停在上面时照样全亮。
    pub fn awaiting(mut self, awaiting: bool) -> Self {
        self.awaiting = awaiting;
        self
    }

    /// 拖着文件在上面停了半秒做什么（换到这个标签，接着往里拖）。
    pub fn on_rest(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_rest = Some(Rc::new(action));
        self
    }

    /// 拖着的文件来了（`true`，开始计时）、走了。
    fn hold(&mut self, over: bool, cx: &mut EventCx<'_, S>) {
        match (over, self.resting.is_some(), &self.on_rest) {
            (true, false, Some(_)) => {
                self.resting = Some((cx.now(), false));
                cx.wake_after(REST);
            }
            (false, _, _) => self.resting = None,
            (true, true, _) | (true, false, None) => {}
        }
    }

    fn light(&mut self, over: bool, cx: &mut EventCx<'_, S>) {
        self.over = over;
        cx.invalidate(self.relight());
    }

    fn relight(&mut self) -> Change {
        if self.lit.is_none() {
            return Change::NONE;
        }
        self.shown.set_target(match (self.over, self.awaiting) {
            (true, _) => 1.0,
            (false, true) => AWAITING,
            (false, false) => 0.0,
        });
        Change::ANIMATE
    }
}

impl<S: 'static> Widget<S> for DropArea<S> {
    fn paints(&self) -> bool {
        self.lit.is_some()
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: DropArea<S> = newer(newer_widget);
        self.content = incoming.content;
        self.takes = incoming.takes;
        self.on_drop = incoming.on_drop;
        self.lit = incoming.lit;
        self.on_rest = incoming.on_rest;
        if self.awaiting == incoming.awaiting {
            return Change::NONE;
        }
        self.awaiting = incoming.awaiting;
        self.relight()
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.shown.step(seconds);
        let shown = quantize(self.shown.value());
        let change = Change::paint_if(&self.painted, &shown);
        self.painted = shown;
        Animation {
            change,
            running: !self.shown.is_settled(),
            ..Animation::IDLE
        }
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        if let (Some(corner), true) = (self.lit, self.painted > 0) {
            let radius = cx.px(cx.theme.radius.of(corner));
            paint_drop_target(painter, cx, cx.bounds, radius, self.shown.value() as f32);
        }
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        Children::New(vec![self.content.take()])
    }

    fn frame(&self) -> Frame {
        self.content.frame()
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let content = cx.children()[0];
        let size = cx.measure(content, constraints);
        cx.place(content, 0.0, 0.0);
        size
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        match event {
            Event::DragOver {
                offered, origin, ..
            } => {
                let takes = (self.takes)(cx.app(), *origin);
                if !takes.any_of(*offered) {
                    return Status::Ignored;
                }
                cx.accept_drop(takes);
                self.light(true, cx);
                self.hold(true, cx);
                Status::Handled
            }
            Event::DragLeft => {
                self.light(false, cx);
                self.hold(false, cx);
                Status::Ignored
            }
            Event::Wake => {
                if let (Some((since, done @ false)), Some(action)) =
                    (&mut self.resting, self.on_rest.clone())
                {
                    if cx.now().saturating_duration_since(*since) >= REST {
                        *done = true;
                        cx.update(|app| action(app));
                    }
                }
                Status::Ignored
            }
            Event::Drop {
                transfer, origin, ..
            } => {
                let (on_drop, dropped) = (Rc::clone(&self.on_drop), transfer.clone());
                let origin = *origin;
                self.light(false, cx);
                self.hold(false, cx);
                cx.update(move |app| on_drop(app, dropped, origin));
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }
}

crate::into_element!(generic DropArea);
