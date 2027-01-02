//! 按住拖着要放到别处的东西（[`crate::Gestures::carries`]）时，跟着指针走、不挡指针的影子（[`see_through`]）。接着它的
//! 一排是 [`crate::drop_row`]；里面自己会排的外面包一层 [`carry_area`]，只报它到了哪。

use std::rc::Rc;

use super::content::Content;
use crate::element::Element;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{
    newer, Change, Children, Event, EventCx, LayoutCx, PointerReach, Status, Widget,
};

/// 指针穿过 `content`：点到、悬停、拖着经过的都是它底下的，或者包着它的那一层。跟着指针走的影子用（不然拖着
/// 它的时候指针底下永远是它自己）；编辑工具栏时栏上的项也用，按下去的是外面拖它的那一层，不是按钮本身。
pub fn see_through<S: 'static>(content: impl Into<Element<S>>) -> Element<S> {
    Element::new(SeeThrough {
        content: Content::new(content),
    })
}

/// 照里面那个占地方（占满的还是占满）。
struct SeeThrough<S: 'static> {
    content: Content<S>,
}

impl<S: 'static> Widget<S> for SeeThrough<S> {
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: SeeThrough<S> = newer(newer_widget);
        let change = Change::layout_if(&self.content.frame(), &incoming.content.frame());
        self.content = incoming.content;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        Children::New(vec![self.content.take()])
    }

    fn frame(&self) -> Frame {
        self.content.frame()
    }

    fn pointer_reach(&self) -> PointerReach {
        PointerReach::Nothing
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let child = cx.children()[0];
        let size = cx.measure(child, constraints);
        cx.place(child, 0.0, 0.0);
        size
    }
}

type Over<S> = Rc<dyn Fn(&mut S, Option<(f32, f32)>)>;

/// 拖着的东西从 `content` 上经过时报给 `on_over`：离它左上角多远（逻辑像素）；离开了、放下了报 `None`。
pub fn carry_area<S: 'static>(
    content: impl Into<Element<S>>,
    on_over: impl Fn(&mut S, Option<(f32, f32)>) + 'static,
) -> Element<S> {
    Element::new(CarryArea {
        content: Content::new(content),
        on_over: Rc::new(on_over),
    })
}

struct CarryArea<S: 'static> {
    content: Content<S>,
    on_over: Over<S>,
}

impl<S: 'static> Widget<S> for CarryArea<S> {
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        *self = newer(newer_widget);
        Change::NONE
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        Children::New(vec![self.content.take()])
    }

    fn frame(&self) -> Frame {
        self.content.frame()
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let child = cx.children()[0];
        let size = cx.measure(child, constraints);
        cx.place(child, 0.0, 0.0);
        size
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        let at = match event {
            Event::CarryOver { x, y } => {
                let (bounds, scale) = (cx.bounds(), cx.scale());
                let from = |start: i32, at: f64| (at - f64::from(start)) as f32 / scale;
                Some((from(bounds.x, *x), from(bounds.y, *y)))
            }
            Event::CarryLeft => None,
            _ => return Status::Ignored,
        };
        let on_over = Rc::clone(&self.on_over);
        cx.update(|app| on_over(app, at));
        Status::Handled
    }
}
