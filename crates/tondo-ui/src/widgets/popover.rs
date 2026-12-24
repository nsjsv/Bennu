//! 按钮下面弹出的一小块（要打字的筛选：自定义后缀、自定义大小）：在窗口里盖住下面的东西，里面的输入框照常拿
//! 键盘、Tab 在里面走。开不开由应用定；在它外面按了交给应用收起（[`Popover::on_dismiss`]），里面的输入框按回车、
//! Esc 收不收也由应用接着定。收起时应用已经不再描述里面的东西，留着原来那棵照原样淡掉，期间点不到、Tab 不到。

use std::rc::Rc;

use tondo::Painter;

use super::appear::{Appear, Appearance};
use super::content::Content;
use crate::element::Element;
use crate::theme::Tone;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{
    newer, Animation, Change, Children, Event, EventCx, Layer, LayoutCx, PaintCx, Status, Widget,
};

/// 尺寸（逻辑像素）。
const PADDING: f32 = 12.0;
const SHADOW_SIGMA: f32 = 12.0;
const SHADOW_OFFSET: f32 = 4.0;
/// 出来时从按钮那边滑多远。
const SLIDE: f32 = -6.0;

type DismissAction<S> = Rc<dyn Fn(&mut S)>;

pub struct Popover<S: 'static> {
    anchor: Content<S>,
    open: bool,
    /// 新描述带来的面板里的东西，交给树以后就空了。
    panel: Option<Element<S>>,
    on_dismiss: Option<DismissAction<S>>,
    appear: Appear,
    painted: Appearance,
}

/// 在 `anchor`（筛选按钮）下面弹出 `panel`；`None` 是收着。
pub fn popover<S: 'static>(anchor: impl Into<Element<S>>, panel: Option<Element<S>>) -> Popover<S> {
    let open = panel.is_some();
    let mut appear = Appear::hidden();
    if open {
        appear.come();
    }
    Popover {
        anchor: Content::new(anchor),
        open,
        panel,
        on_dismiss: None,
        appear,
        painted: Appearance::HIDDEN,
    }
}

impl<S: 'static> Popover<S> {
    /// 开着时在面板外面按了指针。
    pub fn on_dismiss(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(action));
        self
    }

    /// 开着、还在淡掉：看得见。
    fn present(&self) -> bool {
        self.open || self.painted != Appearance::HIDDEN
    }

    fn panel(&self, content: Option<Element<S>>) -> Element<S> {
        Element::new(Panel {
            content,
            look: self.painted,
        })
    }
}

impl<S: 'static> Widget<S> for Popover<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Popover<S> = newer(newer_widget);
        let mut change = Change::NONE;
        if incoming.open != self.open {
            match incoming.open {
                true => self.appear.come(),
                false => self.appear.leave(),
            }
            change |= Change::ANIMATE | Change::LAYOUT;
        }
        self.open = incoming.open;
        self.anchor = incoming.anchor;
        self.panel = incoming.panel;
        self.on_dismiss = incoming.on_dismiss;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let anchor = self.anchor.take();
        let content = self.panel.take();
        let panel = self.present().then(|| self.panel(content));
        Children::New(std::iter::once(anchor).chain(panel).collect())
    }

    fn frame(&self) -> Frame {
        self.anchor.frame()
    }

    fn paints(&self) -> bool {
        false
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let anchor = cx.children()[0];
        let size = cx.measure(anchor, constraints);
        cx.place(anchor, 0.0, 0.0);
        if let Some(panel) = cx.set_float(self.present().then(|| self.panel(None))) {
            cx.fade(panel, self.painted.opacity());
            cx.inert(panel, !self.open);
        }
        size
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.appear.step(seconds);
        let look = self.appear.look();
        let change = Change::layout_if(&self.painted, &look);
        self.painted = look;
        Animation {
            change,
            running: !self.appear.is_settled(),
            ..Animation::IDLE
        }
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        match (event, self.on_dismiss.clone()) {
            (Event::Dismiss, Some(dismiss)) => {
                cx.update(move |app| dismiss(app));
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }
}

crate::into_element!(generic Popover);

/// 面板本身：圆角的浮起一块，里面的东西四周留边。
struct Panel<S: 'static> {
    /// 描述带来的内容；排版时换样子的、收起时的那几份不带，里面的留着。
    content: Option<Element<S>>,
    look: Appearance,
}

impl<S: 'static> Widget<S> for Panel<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Panel<S> = newer(newer_widget);
        let slid = |look: Appearance| look.offset(SLIDE);
        let change = match slid(self.look) == slid(incoming.look) {
            true => Change::NONE,
            false => Change::LAYOUT | Change::PAINT,
        };
        self.look = incoming.look;
        self.content = incoming.content;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        match self.content.take() {
            Some(content) => Children::New(vec![content]),
            None => Children::Keep,
        }
    }

    fn layer(&self) -> Option<Layer> {
        Some(Layer::Dropdown)
    }

    fn reach(&self) -> f32 {
        SHADOW_SIGMA + SHADOW_OFFSET + SLIDE.abs()
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let content = cx.children()[0];
        let padding = cx.px(PADDING).round();
        let size = cx.measure(content, constraints.shrink(2.0 * padding, 2.0 * padding));
        let slide = self.look.offset(cx.px(SLIDE)) as f32;
        cx.place(content, padding, padding + slide);
        constraints.fit(
            Frame::default(),
            Extent::new(size.width + 2.0 * padding, size.height + 2.0 * padding),
            cx.scale(),
        )
    }

    /// 面板是一整块：按在空处不落到底下的东西上（底下可能是能拖动窗口的标题栏）。
    fn event(&mut self, event: &Event, _cx: &mut EventCx<'_, S>) -> Status {
        match event {
            Event::PointerPressed { .. } => Status::Handled,
            _ => Status::Ignored,
        }
    }

    fn ground(&self) -> Option<Tone> {
        Some(Tone::Popover)
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let palette = &cx.theme.palette;
        let bounds = cx.bounds.translate(0, self.look.offset(cx.px(SLIDE)));
        let radius = cx.px(cx.theme.radius.popover);
        let offset = cx.px(SHADOW_OFFSET).round() as i32;
        painter.draw_shadow(bounds, offset, radius, cx.px(SHADOW_SIGMA), palette.shadow);
        painter.fill_rounded_rect(bounds, radius, palette.popover);
    }
}

crate::into_element!(generic Panel);
