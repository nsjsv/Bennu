//! 按住拖着要放到别处的东西（[`crate::Gestures::carries`]）时用的两样：接着它的一排（[`drop_row`]），和跟着指针走、
//! 不挡指针的影子（[`see_through`]）。

use std::rc::Rc;

use super::layout::{Stack, StackProps};
use crate::element::Element;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{newer, Change, Children, Event, EventCx, LayoutCx, Status, Widget};

type Over<S> = Rc<dyn Fn(&mut S, usize)>;
type Left<S> = Rc<dyn Fn(&mut S)>;

/// 横排的一排（[`crate::row`] 怎么摆它就怎么摆），拖着的东西经过时调 `on_over`，给的是中线在指针左边的子控件
/// 有几个：放下就插在这么多个后面。
pub fn drop_row<S: 'static>(
    row: Stack<S>,
    on_over: impl Fn(&mut S, usize) + 'static,
) -> DropRow<S> {
    let (props, children) = row.into_parts();
    DropRow {
        props,
        children,
        on_over: Rc::new(on_over),
        on_left: None,
    }
}

pub struct DropRow<S: 'static> {
    props: StackProps,
    children: Vec<Element<S>>,
    on_over: Over<S>,
    on_left: Option<Left<S>>,
}

impl<S: 'static> DropRow<S> {
    /// 拖着的东西离开了这一排、放下了。
    pub fn on_left(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_left = Some(Rc::new(action));
        self
    }
}

impl<S: 'static> From<DropRow<S>> for Element<S> {
    fn from(row: DropRow<S>) -> Self {
        Element::with_children(
            DropRowWidget {
                props: row.props,
                on_over: row.on_over,
                on_left: row.on_left,
            },
            row.children,
        )
    }
}

struct DropRowWidget<S: 'static> {
    props: StackProps,
    on_over: Over<S>,
    on_left: Option<Left<S>>,
}

impl<S: 'static> Widget<S> for DropRowWidget<S> {
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: DropRowWidget<S> = newer(newer_widget);
        let change = Change::layout_if(&self.props, &incoming.props);
        *self = incoming;
        change
    }

    fn frame(&self) -> Frame {
        self.props.frame()
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        self.props.arrange(cx, constraints)
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        match *event {
            Event::CarryOver { x, .. } => {
                let before = cx
                    .tree
                    .children(cx.node)
                    .iter()
                    .filter(|child| {
                        let bounds = cx.tree.bounds(**child);
                        f64::from(bounds.x) + f64::from(bounds.width) / 2.0 < x
                    })
                    .count();
                let action = self.on_over.clone();
                cx.update(|app| action(app, before));
                Status::Handled
            }
            Event::CarryLeft => {
                if let Some(action) = self.on_left.clone() {
                    cx.update(|app| action(app));
                }
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }
}

/// 指针穿过 `content`：点到、悬停、拖着经过的都是它底下的，或者包着它的那一层。跟着指针走的影子用（不然拖着
/// 它的时候指针底下永远是它自己）；编辑工具栏时栏上的项也用，按下去的是外面拖它的那一层，不是按钮本身。
pub fn see_through<S: 'static>(content: impl Into<Element<S>>) -> Element<S> {
    let content = content.into();
    let content_frame = content.widget.frame();
    Element::new(SeeThrough {
        content: Some(content),
        content_frame,
    })
}

/// 照里面那个占地方（占满的还是占满）。建的时候就记下：外面再包的手势要照它占地方。
struct SeeThrough<S: 'static> {
    content: Option<Element<S>>,
    content_frame: Frame,
}

impl<S: 'static> Widget<S> for SeeThrough<S> {
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: SeeThrough<S> = newer(newer_widget);
        let change = Change::layout_if(&self.content_frame, &incoming.content_frame);
        self.content = incoming.content;
        self.content_frame = incoming.content_frame;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let content = self.content.take().expect("每份新描述都带着内容");
        Children::New(vec![content])
    }

    fn frame(&self) -> Frame {
        self.content_frame
    }

    fn passes_pointer(&self) -> bool {
        true
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let child = cx.children()[0];
        let size = cx.measure(child, constraints);
        cx.place(child, 0.0, 0.0);
        size
    }
}
