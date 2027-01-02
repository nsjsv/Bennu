//! 列表自己的几个子控件：包着应用内容的格子（只画焦点的细边）、拉着的框。点在哪一格、怎么选由
//! 列表管，它们只管样子；选中、悬停的底色在 [`super::glow`]。

use tondo::accesskit::{Action, Node, Role};
use tondo::{Painter, Rect};

use super::course::Course;
use crate::element::{Element, Key};
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{newer, AccessCx, Change, Children, LayoutCx, PaintCx, PointerReach, Widget};

/// 内容在格子里怎么放。点在内容上才算点在条目上，没盖住的地方是空白，能从那里拉框。
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Fit {
    /// 撑满：列表一行就是一个条目，整行都能点。
    Fill,
    /// 按内容自己要的大小放在正中：网格里图标之间的缝是空白。
    Center,
    /// 撑满，左右、上下各空出这么多（逻辑像素）：一列列的。空出来的是空白，能从那里拉框；底色正好盖住能点的。
    Spaced(f32, f32),
    /// 撑满，四边各空出这么多（逻辑像素）：照片墙。照片不透明，底色垫在下面看不见，在空出来的这一圈里露出一个框。
    Framed(f32),
}

/// 照片墙上两个挨着的框之间留的缝，一边一半（逻辑像素）。
pub(super) const FRAME_GAP: (f32, f32) = (1.0, 1.0);

impl Fit {
    /// 左右、上下各空多少（逻辑像素）。
    fn margins(self) -> (f32, f32) {
        match self {
            Self::Fill | Self::Center => (0.0, 0.0),
            Self::Spaced(beside, above) => (beside, above),
            Self::Framed(margin) => (margin, margin),
        }
    }
}

/// 一格选中相关的样子，由列表按选中算好给它。选中、悬停的底色是列表垫在底下的果冻块
/// （[`super::glow`]），格子自己只画焦点的细边。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Mark {
    /// 键盘焦点在这里、它却没选中（Ctrl+方向键挪过来的）：画一圈细边，看得出焦点在哪。
    pub(crate) focus_ring: bool,
}

/// 读屏软件念的：第几项（从 0 数）、一共几项、选没选中。不影响画。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Entry {
    pub(crate) index: usize,
    pub(crate) count: usize,
    pub(crate) selected: bool,
}

pub(crate) struct Cell<S: 'static> {
    /// 新描述带来的内容，交给树以后就空了。
    content: Option<Element<S>>,
    /// 条目已经没了，正缩回文件夹底下：里面留着原来那棵，点不到。
    gone: bool,
    fit: Fit,
    mark: Mark,
    entry: Entry,
}

/// 条目没了的那一格：键对上原来的格子，里面照原样留着，缩回去以后再拿掉。
pub(crate) fn gone_cell<S: 'static>(key: Key) -> Element<S> {
    let mut element = Element::new(Cell {
        content: None,
        gone: true,
        fit: Fit::Fill,
        mark: Mark::default(),
        entry: Entry {
            index: 0,
            count: 0,
            selected: false,
        },
    });
    element.key = Some(key);
    element
}

pub(crate) fn cell<S: 'static>(
    content: Element<S>,
    fit: Fit,
    mark: Mark,
    entry: Entry,
) -> Element<S> {
    Element::new(Cell {
        content: Some(content),
        gone: false,
        fit,
        mark,
        entry,
    })
}

impl<S: 'static> Widget<S> for Cell<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Cell<S> = newer(newer_widget);
        self.gone = incoming.gone;
        if self.gone {
            return Change::NONE;
        }
        let change = Change::layout_if(&self.fit, &incoming.fit)
            | Change::paint_if(&self.mark, &incoming.mark);
        self.content = incoming.content;
        self.fit = incoming.fit;
        self.mark = incoming.mark;
        self.entry = incoming.entry;
        change
    }

    /// 名字是格子里的字（文件名、大小、时间），框架从内容里取。
    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<Node> {
        let mut node = Node::new(Role::ListBoxOption);
        node.set_position_in_set(self.entry.index + 1);
        node.set_size_of_set(self.entry.count);
        node.set_selected(self.entry.selected);
        node.add_action(Action::Click);
        Some(node)
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        match self.gone {
            true => Children::Keep,
            false => Children::New(vec![self.content.take().expect("每份新描述都带着内容")]),
        }
    }

    fn pointer_reach(&self) -> PointerReach {
        match self.gone {
            true => PointerReach::Nothing,
            false => PointerReach::Whole,
        }
    }

    fn frame(&self) -> Frame {
        Frame::default()
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let content = cx.children()[0];
        let room = match self.fit {
            Fit::Fill => constraints,
            Fit::Center => Constraints::new(constraints.max.width, constraints.max.height),
            Fit::Spaced(..) | Fit::Framed(_) => {
                let (beside, above) = self.fit.margins();
                let room = |whole: f32, gap: f32| (whole - 2.0 * cx.px(gap).round()).max(0.0);
                Constraints::tight(
                    room(constraints.max.width, beside),
                    room(constraints.max.height, above),
                )
            }
        };
        let size = cx.measure(content, room);
        cx.place(
            content,
            ((constraints.max.width - size.width) / 2.0)
                .max(0.0)
                .round(),
            ((constraints.max.height - size.height) / 2.0)
                .max(0.0)
                .round(),
        );
        constraints.max
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        if !self.mark.focus_ring {
            return;
        }
        let (beside, above) = match self.fit {
            Fit::Fill | Fit::Center => (0.0, 1.0),
            Fit::Spaced(beside, above) => (beside, above),
            Fit::Framed(_) => FRAME_GAP,
        };
        let (beside, above) = (cx.px(beside).round() as i32, cx.px(above).round() as i32);
        let bounds = cx.bounds;
        let rect = Rect::from_edges(
            bounds.x + beside,
            bounds.y + above,
            bounds.right() - beside,
            bounds.bottom() - above,
        );
        painter.stroke_rounded_rect(
            rect,
            cx.px(cx.theme.radius.row),
            cx.px(1.0).round(),
            cx.theme.palette.accent.with_alpha(0.7),
        );
    }
}

crate::into_element!(generic Cell);

/// 拉着的框在一行上的那一条：强调色的淡底，两边细边，框的上边、下边落在这一行时也画上（带圆角）。
/// 框按行切成一条条、跟着内容滚：自动滚时只有新露出来的行和框的下边要画，整片框不用每帧重画。
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Strip {
    pub(super) course: Course,
    pub(super) top: bool,
    pub(super) bottom: bool,
}

impl<S: 'static> Widget<S> for Strip {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Strip = newer(newer_widget);
        let change = Change::paint_if(self, &incoming);
        *self = incoming;
        change
    }

    fn layout(&mut self, _cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        constraints.min
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let accent = cx.theme.palette.accent;
        let radius = cx.px(3.0);
        // 框的上下边不在这一行的那一头伸出去，圆角和横边落在外面被裁掉，只剩两边的竖线。
        let reach = radius.ceil() as i32 + 1;
        let mut rect = self.course.turn_rect(cx.bounds);
        if !self.top {
            rect.y -= reach;
            rect.height += reach;
        }
        if !self.bottom {
            rect.height += reach;
        }
        let rect = self.course.turn_rect(rect);
        painter.fill_rounded_rect(rect, radius, accent.with_alpha(0.12));
        painter.stroke_rounded_rect(rect, radius, cx.px(1.0).round(), accent.with_alpha(0.6));
    }
}

crate::into_element!(Strip);
