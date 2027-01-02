//! 条目顺着哪边排：一般往下排；胶片条（[`filmstrip`]）、一列列的（[`columnar`]）横过来往右排。列表里面一律按往下排的算
//! （「上下」是顺着排的方向，「左右」是横过来的），横着排的只在边上把两个方向对调：窗口里的点、方向键进来时，摆子控件、
//! 画的时候出去时。
//!
//! 胶片条：光标换了就滑到它在正中，两头的到边为止；放得下时整条在正中；变宽变窄时正中的还在正中。
//!
//! 一列列的：网格横过来，一「行」是窗口里的一列。分了组的每组另起一列，组名写在它头一列的顶上，各列都让出这一截。
//!
//! 就地展开、条纹、索引栏是往下排的才有的。

use std::ops::Range;
use std::rc::Rc;

use tondo::{Axis, Key, Rect};

use super::cell::Fit;
use super::{collection, List, Rows, ROWS_PER_STEP};
use crate::element::{Element, Key as ElementKey};
use crate::tree::NodeId;
use crate::units::{fill, Constraints, Extent, Frame, Length};
use crate::widget::LayoutCx;
use crate::widgets::scroller::{Scroller, GUTTER};

/// 一列列的每一项左右、上下各空多少（逻辑像素）。
const COLUMN_GAP: (f32, f32) = (4.0, 1.0);
/// 一列列的组和组之间多空多少。
pub(super) const GROUP_GAP: f64 = 16.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Course {
    Down,
    Film,
    Columns,
}

/// 一个列表的看法。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct Look {
    pub(super) course: Course,
    pub(super) grid: bool,
    pub(super) table: bool,
    /// 应用说的（[`List::look`]）。
    pub(super) named: Option<ElementKey>,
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
        course: Course::Film,
        scroller: Scroller::new(Axis::Horizontal),
        frame: Frame {
            width: fill(),
            height: Length::Fixed(cell.1 + GUTTER),
        },
        ..strip
    }
}

/// `count` 个条目从上往下排，排满一列再换右边一列，整块横着滚：每列 `cell.0` 宽，每项 `cell.1` 高（逻辑像素），一列放得下
/// 几项就放几项，余下的空在底下。上下键走一项，左右键走一列；选、拖、放、分组都和 [`super::grid`] 一样。
pub fn columnar<S: 'static>(
    count: usize,
    cell: (f32, f32),
    item: impl Fn(&S, usize) -> Element<S> + 'static,
) -> List<S> {
    let columns = collection(count, cell.0, Some(cell.1), Rows::Items(Rc::new(item)));
    List {
        course: Course::Columns,
        fit: Fit::Spaced(COLUMN_GAP.0, COLUMN_GAP.1),
        scroller: Scroller::new(Axis::Horizontal),
        ..columns
    }
}

impl Course {
    pub(super) fn turn<T>(self, (x, y): (T, T)) -> (T, T) {
        match self {
            Self::Down => (x, y),
            Self::Film | Self::Columns => (y, x),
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

    /// 方向键按排的方向是哪个。胶片条只有一条，上下键也走一个。
    pub(super) fn turn_key(self, key: Key) -> Key {
        match (self, key) {
            (Self::Film | Self::Columns, Key::Left) => Key::Up,
            (Self::Film | Self::Columns, Key::Right) => Key::Down,
            (Self::Columns, Key::Up) => Key::Left,
            (Self::Columns, Key::Down) => Key::Right,
            (Self::Down | Self::Film | Self::Columns, key) => key,
        }
    }

    /// 滚轮一格滚几行。一列有好几行那么宽，一格滚一列。
    pub(super) fn rows_per_step(self) -> f64 {
        match self {
            Self::Down | Self::Film => ROWS_PER_STEP,
            Self::Columns => 1.0,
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
            Self::Down | Self::Columns => 0.0,
            Self::Film => ((room - content) / 2.0).max(0.0).floor(),
        }
    }

    /// 要露出光标那一项（占着 `span`，逻辑像素）时，内容里哪一段要在看得见的 `viewport` 里。往下排的，底下有 `covered` 那么
    /// 高被盖着。
    pub(super) fn shows(self, span: Range<f64>, viewport: f64, covered: f64) -> Range<f64> {
        match self {
            Self::Down => span.start..span.end + covered,
            Self::Columns => span,
            Self::Film => {
                let start = (span.start + span.end - viewport) / 2.0;
                start..start + viewport
            }
        }
    }
}
