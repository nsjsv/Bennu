//! 条目顺着哪边排：一般往下排，胶片条（[`filmstrip`]）横过来往右排。列表里面一律按往下排的算（「上下」是顺着排的方向，
//! 「左右」是横过来的），横着排的只在边上把两个方向对调：窗口里的点、方向键进来时，摆子控件、画的时候出去时。
//!
//! 胶片条：光标换了就滑到它在正中，两头的到边为止；放得下时整条在正中；变宽变窄时正中的还在正中。分组、展开、条纹、
//! 索引栏是往下排的才有的。

use std::ops::Range;
use std::rc::Rc;

use tondo::{Axis, Key, Rect};

use super::{collection, List, Rows};
use crate::element::Element;
use crate::tree::NodeId;
use crate::units::{fill, Constraints, Extent, Frame, Length};
use crate::widget::LayoutCx;
use crate::widgets::scroller::{Scroller, GUTTER};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Course {
    Down,
    Across,
}

/// `count` 个条目横着排成一条，每个 `cell.0` 宽、`cell.1` 高（逻辑像素），占满给它的宽；底下留着滚动条那一条。选、拖、
/// 放、键盘都和 [`super::list`] 一样，左右键走一个。
pub fn filmstrip<S: 'static>(
    count: usize,
    cell: (f32, f32),
    item: impl Fn(&S, usize) -> Element<S> + 'static,
) -> List<S> {
    let strip = collection(count, cell.0, None, Rows::Items(Rc::new(item)));
    List {
        course: Course::Across,
        scroller: Scroller::new(Axis::Horizontal),
        frame: Frame {
            width: fill(),
            height: Length::Fixed(cell.1 + GUTTER),
        },
        ..strip
    }
}

impl Course {
    pub(super) fn turn<T>(self, (x, y): (T, T)) -> (T, T) {
        match self {
            Self::Down => (x, y),
            Self::Across => (y, x),
        }
    }

    pub(super) fn turn_rect(self, rect: Rect) -> Rect {
        let (x, y) = self.turn((rect.x, rect.y));
        let (width, height) = self.turn((rect.width, rect.height));
        Rect::new(x, y, width, height)
    }

    pub(super) fn turn_extent(self, extent: Extent) -> Extent {
        let (width, height) = self.turn((extent.width, extent.height));
        Extent::new(width, height)
    }

    pub(super) fn turn_constraints(self, room: Constraints) -> Constraints {
        Constraints {
            min: self.turn_extent(room.min),
            max: self.turn_extent(room.max),
        }
    }

    pub(super) fn turn_frame(self, frame: Frame) -> Frame {
        let (width, height) = self.turn((frame.width, frame.height));
        Frame { width, height }
    }

    /// 往下排的上下键走一个；横着排的左右键也走一个。
    pub(super) fn turn_key(self, key: Key) -> Key {
        match (self, key) {
            (Self::Across, Key::Left) => Key::Up,
            (Self::Across, Key::Right) => Key::Down,
            (Self::Across | Self::Down, key) => key,
        }
    }

    /// 把子控件摆在 `(x, y)`，正好 `width`×`height` 大。
    pub(super) fn seat<S: 'static>(
        self,
        cx: &mut LayoutCx<'_, S>,
        child: NodeId,
        (x, y): (f64, f64),
        (width, height): (f64, f64),
    ) {
        let (width, height) = self.turn((width, height));
        cx.measure(child, Constraints::tight(width as f32, height as f32));
        let (x, y) = self.turn((x, y));
        cx.place(child, x as f32, y as f32);
    }

    /// 内容 `content` 长、看得见的有 `room`（物理像素）那么长：第一个条目前面空多少。
    pub(super) fn lead(self, content: f32, room: f32) -> f32 {
        match self {
            Self::Down => 0.0,
            Self::Across => ((room - content) / 2.0).max(0.0).floor(),
        }
    }

    /// 要露出光标那一项（占着 `span`，逻辑像素）时，内容里哪一段要在看得见的 `viewport` 里。
    pub(super) fn shows(self, span: Range<f64>, viewport: f64) -> Range<f64> {
        match self {
            Self::Down => span,
            Self::Across => {
                let start = (span.start + span.end - viewport) / 2.0;
                start..start + viewport
            }
        }
    }
}
