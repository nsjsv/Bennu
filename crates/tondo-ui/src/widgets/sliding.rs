//! 从边上滑出来、滑回去的一格（分栏里的一栏、窗口边上收得起来的面板）：里面一直按整个那么大排，滑的时候只挪不重排，还没
//! 出来的那一截裁掉。收着的应用已经不再描述，里面留着原来的，停在收之前的样子（[`LayoutCx::freeze`]），滑回去了由外面拿掉。

use crate::element::{hash_key, Element};
use crate::units::{fill, Axis, Constraints, Extent, Frame};
use crate::widget::{newer, Change, Children, Edge, LayoutCx, Overflow, Widget};

/// 露出来的是哪一头：它从哪条边底下滑出来。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shows {
    /// 先露开头：从后面（右边、下面）那条边进来。
    Head,
    /// 先露末尾：从前面（左边、上面）那条边进来。
    Tail,
}

pub(super) struct Sliding<S: 'static> {
    axis: Axis,
    shows: Shows,
    /// 新描述带来的，交给树以后就空了；收着的没有。
    content: Option<Element<S>>,
    shut: bool,
    /// 第几次滑出来：收到一半又要的是新的一个，原来那个已经停住了。
    opened: u32,
    /// 还有一截没出来。
    partly: bool,
}

/// 沿着 `axis` 滑的一格。`content` 是 `None` 时正滑回去，里面照原样留着。
pub(super) fn sliding<S: 'static>(
    axis: Axis,
    shows: Shows,
    content: Option<Element<S>>,
) -> Element<S> {
    Element::new(Sliding {
        axis,
        shows,
        shut: content.is_none(),
        content,
        opened: 0,
        partly: false,
    })
}

impl<S: 'static> Widget<S> for Sliding<S> {
    /// 只摆子控件，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Sliding<S> = newer(newer_widget);
        let how = |slot: &Sliding<S>| (slot.axis, slot.shows, slot.shut);
        let change = Change::layout_if(&how(self), &how(&incoming));
        if self.shut && !incoming.shut {
            self.opened += 1;
        }
        self.shut = incoming.shut;
        self.axis = incoming.axis;
        self.shows = incoming.shows;
        self.content = incoming.content;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        match self.content.take() {
            Some(mut content) => {
                content.key = Some(hash_key(&(self.opened, content.key)));
                Children::New(vec![content])
            }
            None => Children::Keep,
        }
    }

    fn frame(&self) -> Frame {
        Frame {
            width: fill(),
            height: fill(),
        }
    }

    /// 沿着滑的方向，`constraints` 最小是露出来的那么长，最大是整个那么长；不限长的是整个都露着，里面要多大就多大。
    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let content = cx.children()[0];
        if self.shut {
            cx.freeze(content);
        }
        let Constraints { min, max } = constraints;
        let whole = match self.axis {
            Axis::Horizontal if max.width.is_finite() => Extent::new(max.width, min.height),
            Axis::Vertical if max.height.is_finite() => Extent::new(min.width, max.height),
            Axis::Horizontal | Axis::Vertical => {
                self.partly = false;
                cx.place(content, 0.0, 0.0);
                return cx.measure(content, constraints);
            }
        };
        let size = cx.measure(content, Constraints { min: whole, max });
        let (shown, hidden) = match self.axis {
            Axis::Horizontal => (Extent::new(min.width, size.height), max.width - min.width),
            Axis::Vertical => (Extent::new(size.width, min.height), max.height - min.height),
        };
        self.partly = hidden > 0.0;
        let at = match self.shows {
            Shows::Head => 0.0,
            Shows::Tail => -hidden,
        };
        match self.axis {
            Axis::Horizontal => cx.place(content, at, 0.0),
            Axis::Vertical => cx.place(content, 0.0, at),
        }
        shown
    }

    /// 全出来了不裁：输入框的圈、悬停底画在里面的边上，横着滚的内容能滑到浮着的面板底下去。
    fn overflow(&self) -> Overflow {
        match (self.partly, self.axis, self.shows) {
            (false, ..) => Overflow::Visible,
            (true, Axis::Horizontal, Shows::Head) => Overflow::Cut(Edge::Right),
            (true, Axis::Horizontal, Shows::Tail) => Overflow::Cut(Edge::Left),
            (true, Axis::Vertical, Shows::Head) => Overflow::Cut(Edge::Bottom),
            (true, Axis::Vertical, Shows::Tail) => Overflow::Cut(Edge::Top),
        }
    }
}

crate::into_element!(generic Sliding);
