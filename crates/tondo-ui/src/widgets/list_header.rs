//! 详细列表的表头：钉在上面不跟着竖着滚，跟着横着滚。点标题换排序，拖标题换列的先后，拖两列交界的缝改宽。
//! 底色自己画满（和列表一样）：行滚到表头底下时被它盖住。

use std::cell::RefCell;
use std::rc::Rc;

use tondo::{Axis, Painter, PointerButton, PointerShape, Spring, SpringParams};

use super::columns::{widths, Column, SortOrder, CELL_PADDING, MIN_COLUMN_WIDTH};
use crate::element::Element;
use crate::theme::{Corner, TextSize, Tone};
use crate::units::{Align, Constraints, Extent};
use crate::widget::{
    newer, Animation, Change, Children, Event, EventCx, LayoutCx, PaintCx, Status, Widget,
};
use crate::widgets::context_menu::context_menu;
use crate::widgets::jelly::BOUNCE;
use crate::widgets::menu_item::MenuItem;
use crate::widgets::press::hand;
use crate::widgets::reorder::LiftCard;
use crate::widgets::scroller::Scroller;
use crate::widgets::slide::{Released, Slide};
use crate::widgets::text::text;

pub(super) type CellBuilder<S> = Rc<dyn Fn(&S, usize, usize) -> Element<S>>;
pub(super) type SortAction<S> = Rc<dyn Fn(&mut S, usize)>;
pub(super) type ResizeAction<S> = Rc<dyn Fn(&mut S, &[f32])>;
pub(super) type ReorderAction<S> = Rc<dyn Fn(&mut S, usize, usize)>;
pub(super) type MenuItems<S> = Rc<dyn Fn(&S) -> Vec<MenuItem<S>>>;

/// 表头多高（逻辑像素）。标题用说明那一档的字：比行里的字小一号，不抢内容。
pub(crate) const HEADER_HEIGHT: f32 = 32.0;
/// 标题悬停时的淡底上下各缩进多少（逻辑像素）。
const TITLE_INSET: f32 = 3.0;
/// 排序箭头多宽、箭头尖离两头多高（逻辑像素），离标题多远。
const ARROW_WIDTH: f32 = 8.0;
const ARROW_RISE: f32 = 2.25;
const ARROW_GAP: f32 = 5.0;
const ARROW_STROKE: f32 = 1.4;
/// 改宽的那条缝多宽（逻辑像素，跨在两列交界上）；指针在上面时画出来的竖线多高（占表头的几成）。
const DIVIDER_WIDTH: f32 = 8.0;
const DIVIDER_LINE: f32 = 0.5;

/// 详细列表才有的：列、每格怎么生成、排序、点了拖了做什么，以及横着滚到哪。
pub(super) struct Table<S: 'static> {
    pub(super) columns: Rc<[Column]>,
    /// 第几行第几列的格子。
    pub(super) cell: CellBuilder<S>,
    pub(super) sort: Option<(usize, SortOrder)>,
    pub(super) on_sort: Option<SortAction<S>>,
    pub(super) on_reorder: Option<ReorderAction<S>>,
    pub(super) on_resize: Option<ResizeAction<S>>,
    pub(super) on_resized: Option<ResizeAction<S>>,
    /// 在表头上按右键弹出的菜单（哪几列显示）；没有时右键表头什么都不做。
    pub(super) menu: Option<MenuItems<S>>,
    pub(super) across: Scroller,
}

impl<S: 'static> Table<S> {
    pub(super) fn new(columns: Rc<[Column]>, cell: CellBuilder<S>) -> Self {
        Self {
            columns,
            cell,
            sort: None,
            on_sort: None,
            on_reorder: None,
            on_resize: None,
            on_resized: None,
            menu: None,
            across: Scroller::new(Axis::Horizontal),
        }
    }

    /// 换上新描述带来的列、排序、动作，横着滚到哪留着。
    pub(super) fn merge(&mut self, incoming: Table<S>) -> Change {
        let change = Change::layout_if(&self.columns, &incoming.columns);
        self.columns = incoming.columns;
        self.cell = incoming.cell;
        self.sort = incoming.sort;
        self.on_sort = incoming.on_sort;
        self.on_reorder = incoming.on_reorder;
        self.on_resize = incoming.on_resize;
        self.on_resized = incoming.on_resized;
        self.menu = incoming.menu;
        change
    }

    pub(super) fn header(&self) -> Element<S> {
        let header = Element::new(Header {
            columns: self.columns.clone(),
            sort: self.sort,
            on_sort: self.on_sort.clone(),
            on_reorder: self.on_reorder.clone(),
            slide: Rc::new(RefCell::new(Slide::new())),
            on_resize: self.on_resize.clone(),
            on_resized: self.on_resized.clone(),
            shown: Rc::from([]),
            menu_opens: self.menu.is_some(),
        });
        match self.menu.clone() {
            Some(items) => context_menu(header, move |app: &S| items(app)).into(),
            None => header,
        }
    }
}

/// 表头：先是拖着标题时垫在它底下的卡片，再是各列的标题，能改宽时再是各列右边的缝（后画的先收到指针，缝压在
/// 标题上）。
pub(crate) struct Header<S: 'static> {
    columns: Rc<[Column]>,
    sort: Option<(usize, SortOrder)>,
    on_sort: Option<SortAction<S>>,
    on_reorder: Option<ReorderAction<S>>,
    /// 各个标题画在哪：按住标题拖的是标题自己（点和拖是同一下），排的是这里。
    slide: Rc<RefCell<Slide>>,
    on_resize: Option<ResizeAction<S>>,
    on_resized: Option<ResizeAction<S>>,
    /// 上次排版各列排出来多宽（逻辑像素）：给各条缝，拖的时候按它报。重新描述时列没变就不重排，
    /// 得留着。
    shown: Rc<[f32]>,
    /// 外面包着表头的菜单：右键留给它开。
    menu_opens: bool,
}

impl<S: 'static> Widget<S> for Header<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Header<S> = newer(newer_widget);
        let change = Change::layout_if(&self.columns, &incoming.columns);
        self.columns = incoming.columns;
        self.sort = incoming.sort;
        self.on_sort = incoming.on_sort;
        self.on_reorder = incoming.on_reorder;
        self.on_resize = incoming.on_resize;
        self.on_resized = incoming.on_resized;
        self.menu_opens = incoming.menu_opens;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let titles = self.columns.iter().enumerate().map(|(index, column)| {
            let sorted = self
                .sort
                .and_then(|(sorted, order)| (sorted == index).then_some(order));
            title(
                index,
                column,
                sorted,
                self.on_sort.clone(),
                self.on_reorder.clone(),
                Rc::clone(&self.slide),
            )
        });
        let card = Element::new(LiftCard {
            corner: Corner::Inner,
        });
        let dividers = self.on_resize.iter().flat_map(|action| {
            (0..self.columns.len()).map(|column| {
                let resized = self.on_resized.clone();
                divider(column, self.shown.clone(), action.clone(), resized)
            })
        });
        Children::New([card].into_iter().chain(titles).chain(dividers).collect())
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let scale = cx.scale();
        let size = constraints.max;
        let widths = widths(&self.columns, size.width.round() as i32, scale);
        // 拖的时候按各列现在排出来的宽报：多出来的宽分给了要的列，按设定的宽算的话会有一段拖了
        // 不动。
        self.shown = widths.iter().map(|width| *width as f32 / scale).collect();
        let children = cx.children();
        let (&card, rest) = children.split_first().expect("第一个是卡片");
        let (titles, dividers) = rest.split_at(self.columns.len());
        let mut slide = self.slide.borrow_mut();
        slide.lay(widths.iter().map(|width| *width as f32), 0.0);
        let divider_width = (DIVIDER_WIDTH * scale).round();
        let mut x = 0.0;
        for (index, width) in widths.into_iter().enumerate() {
            let width = width as f32;
            cx.measure(titles[index], Constraints::tight(width, size.height));
            cx.place(titles[index], slide.drawn(index), 0.0);
            let is_carried = slide.carried() == Some(index);
            cx.lift(titles[index], is_carried);
            if is_carried {
                let inset = cx.px(TITLE_INSET).round();
                cx.measure(card, Constraints::tight(width, size.height - 2.0 * inset));
                cx.place(card, slide.drawn(index), inset);
            }
            x += width;
            if let (Some(node), Some(action)) = (dividers.get(index), &self.on_resize) {
                let fresh = divider(
                    index,
                    self.shown.clone(),
                    action.clone(),
                    self.on_resized.clone(),
                );
                let node = cx.update_child(*node, fresh);
                cx.measure(node, Constraints::tight(divider_width, size.height));
                // 跨在交界上；最后一列的缩回表头里：伸出去的一半点不到（指针先得落在表头上）。
                let left = (x - (divider_width / 2.0).round()).min(size.width - divider_width);
                cx.place(node, left, 0.0);
            }
        }
        if slide.carried().is_none() {
            cx.measure(card, Constraints::tight(0.0, 0.0));
            cx.place(card, 0.0, 0.0);
        }
        cx.lift(card, true);
        cx.fade(card, slide.lift());
        if slide.is_moving() {
            cx.animate();
        }
        size
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let (change, running) = self.slide.borrow_mut().step(seconds);
        Animation {
            change,
            running,
            ..Animation::IDLE
        }
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        painter.clear(cx.bounds, cx.ground);
    }

    fn pinned(&self) -> bool {
        true
    }

    /// 按在表头上的都到此为止：不落到底下的行上，也不弹出文件的右键菜单。
    fn event(&mut self, event: &Event, _cx: &mut EventCx<'_, S>) -> Status {
        match event {
            Event::PointerPressed {
                button: PointerButton::Secondary,
                ..
            } if self.menu_opens => Status::Ignored,
            Event::PointerPressed { .. } | Event::PointerReleased { .. } => Status::Handled,
            _ => Status::Ignored,
        }
    }
}

crate::into_element!(generic Header);

/// 一列的标题：能排序时悬停浮出淡底、点了换排序，按住拖开换列的先后；按它排着时旁边一个小箭头，换方向时箭头翻过去。
struct Title<S: 'static> {
    column: usize,
    align: Align,
    sorted: Option<SortOrder>,
    on_sort: Option<SortAction<S>>,
    on_reorder: Option<ReorderAction<S>>,
    slide: Rc<RefCell<Slide>>,
    /// 新描述带来的字，交给树以后就空了。
    label: Option<Element<S>>,
    /// 淡底：0 没有，1 悬停，按下更深一点。
    hover: Spring,
    pressed: bool,
    /// 箭头显出多少（0..1）、尖朝哪（1 朝上是从小到大，-1 朝下）。
    arrow: Spring,
    tip: Spring,
    /// 箭头放在哪（物理像素，相对自己左边）：在字靠里的那一边。
    arrow_x: f32,
    painted: (u8, u8, i8),
}

fn title<S: 'static>(
    column: usize,
    spec: &Column,
    sorted: Option<SortOrder>,
    on_sort: Option<SortAction<S>>,
    on_reorder: Option<ReorderAction<S>>,
    slide: Rc<RefCell<Slide>>,
) -> Element<S> {
    let tone = if sorted.is_some() {
        Tone::Text
    } else {
        Tone::Muted
    };
    let label = text(spec.title.clone()).size(TextSize::Caption).tone(tone);
    let tip = tip_of(sorted.unwrap_or(SortOrder::Ascending));
    Element::new(Title {
        column,
        align: spec.align,
        sorted,
        on_sort,
        on_reorder,
        slide,
        label: Some(label.into()),
        hover: Spring::new(0.0, SpringParams::FADE),
        pressed: false,
        arrow: Spring::new(f64::from(u8::from(sorted.is_some())), SpringParams::FADE),
        tip: Spring::new(tip, BOUNCE),
        arrow_x: 0.0,
        painted: (0, 0, 0),
    })
}

fn tip_of(order: SortOrder) -> f64 {
    match order {
        SortOrder::Ascending => 1.0,
        SortOrder::Descending => -1.0,
    }
}

impl<S: 'static> Title<S> {
    fn look(&self) -> (u8, u8, i8) {
        let byte = |value: f64| (value.clamp(0.0, 2.0) * 100.0).round() as u8;
        (
            byte(self.hover.value()),
            byte(self.arrow.value()),
            (self.tip.value().clamp(-1.5, 1.5) * 80.0).round() as i8,
        )
    }
}

impl<S: 'static> Widget<S> for Title<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Title<S> = newer(newer_widget);
        let mut change = Change::layout_if(&self.align, &incoming.align);
        if incoming.sorted != self.sorted {
            // 换了排序的列：箭头在新的那列淡入、旧的那列淡出；同一列换方向：箭头翻过去。
            self.arrow
                .set_target(f64::from(u8::from(incoming.sorted.is_some())));
            if let Some(order) = incoming.sorted {
                match self.sorted {
                    Some(_) => self.tip.set_target(tip_of(order)),
                    None => self.tip.jump_to(tip_of(order)),
                }
            }
            change |= Change::ANIMATE;
        }
        if incoming.on_sort.is_none() {
            self.hover.set_target(0.0);
            change |= Change::ANIMATE;
        }
        self.column = incoming.column;
        self.align = incoming.align;
        self.sorted = incoming.sorted;
        self.on_sort = incoming.on_sort;
        self.on_reorder = incoming.on_reorder;
        self.slide = incoming.slide;
        self.label = incoming.label;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        Children::New(vec![self.label.take().expect("每份新描述都带着字")])
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let size = constraints.max;
        let padding = cx.px(CELL_PADDING).round();
        let arrow = cx.px(ARROW_WIDTH + ARROW_GAP).round();
        // 箭头的地方总留着：换排序的列时标题不跳。
        let room = (size.width - 2.0 * padding - arrow).max(0.0);
        let label = cx.children()[0];
        let measured = cx.measure(label, Constraints::new(room, size.height));
        let x = match self.align {
            Align::End => size.width - padding - measured.width,
            Align::Start => padding,
            Align::Center => padding + ((room - measured.width) / 2.0).max(0.0).round(),
        };
        self.arrow_x = match self.align {
            Align::End => x - arrow,
            Align::Start | Align::Center => x + measured.width + cx.px(ARROW_GAP).round(),
        };
        cx.place(
            label,
            x,
            ((size.height - measured.height) / 2.0).max(0.0).round(),
        );
        size
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let palette = &cx.theme.palette;
        let (hover, arrow, tip) = self.painted;
        if hover > 0 {
            let inset = cx.px(TITLE_INSET).round() as i32;
            let mut rect = cx.bounds;
            rect.y += inset;
            rect.height -= 2 * inset;
            let alpha = f32::from(hover) / 100.0;
            painter.fill_rounded_rect(
                rect,
                cx.px(cx.theme.radius.inner),
                palette.state_layer(0.07 * alpha),
            );
        }
        if arrow > 0 {
            // 尖在中间，两头在两边：尖从上翻到下时中间压成一条横线再弯过去。
            let rise = cx.px(ARROW_RISE) * f32::from(tip) / 80.0;
            let left = cx.bounds.x as f32 + self.arrow_x;
            let right = left + cx.px(ARROW_WIDTH);
            let middle = cx.bounds.y as f32 + cx.bounds.height as f32 / 2.0;
            let color = palette
                .muted
                .with_alpha(palette.muted.a * f32::from(arrow) / 100.0);
            painter.draw_polyline(
                &[
                    (left, middle + rise),
                    ((left + right) / 2.0, middle - rise),
                    (right, middle + rise),
                ],
                cx.px(ARROW_STROKE),
                color,
            );
        }
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        let Some(action) = self.on_sort.clone() else {
            return Status::Ignored;
        };
        match *event {
            Event::Hovered(inside) => {
                if !self.pressed {
                    self.hover.set_target(f64::from(u8::from(inside)));
                }
                Status::Ignored
            }
            Event::PointerPressed {
                x,
                button: PointerButton::Primary,
                ..
            } => {
                self.pressed = true;
                self.hover.set_target(1.7);
                if self.on_reorder.is_some() {
                    self.slide.borrow_mut().press(self.column, x);
                }
                cx.capture_pointer();
                Status::Handled
            }
            Event::PointerMoved { x, .. } if self.pressed => {
                if let Some(change) = self.slide.borrow_mut().drag(x, cx.scale()) {
                    cx.invalidate(change);
                }
                Status::Handled
            }
            Event::PointerReleased { x, y, .. } if self.pressed => {
                self.pressed = false;
                let inside = cx.bounds().contains(x, y);
                self.hover.set_target(f64::from(u8::from(inside)));
                let released = self.slide.borrow_mut().release();
                match released {
                    Some(Released::Moved { from, to }) => {
                        // 这个位置上换成了别的列，指针跟着拖走的那列去了。
                        self.hover.set_target(0.0);
                        let reorder = self.on_reorder.clone().expect("按下时看过有");
                        cx.update(|app| reorder(app, from, to));
                        cx.invalidate(Change::LAYOUT);
                    }
                    Some(Released::Returned) => cx.invalidate(Change::LAYOUT),
                    Some(Released::Pressed(_)) | None if inside => {
                        let column = self.column;
                        cx.update(|app| action(app, column));
                    }
                    Some(Released::Pressed(_)) | None => {}
                }
                Status::Handled
            }
            Event::HoldCancelled if self.slide.borrow_mut().cancel() => {
                self.pressed = false;
                self.hover.set_target(0.0);
                cx.invalidate(Change::LAYOUT);
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }

    fn pointer_shape(&self) -> PointerShape {
        hand(self.on_sort.is_some())
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.hover.step(seconds);
        self.arrow.step(seconds);
        self.tip.step(seconds);
        let look = self.look();
        let change = Change::paint_if(&self.painted, &look);
        self.painted = look;
        Animation {
            change,
            running: !self.hover.is_settled() || !self.arrow.is_settled() || !self.tip.is_settled(),
            ..Animation::IDLE
        }
    }
}

crate::into_element!(generic Title);

/// 一列右边那条能拖的缝：指针在上面时换成左右拖的光标、画一条竖线，拖着改这一列的宽。
struct Divider<S: 'static> {
    column: usize,
    /// 各列现在排出来多宽（逻辑像素），表头排版时给。
    widths: Rc<[f32]>,
    on_resize: ResizeAction<S>,
    on_resized: Option<ResizeAction<S>>,
    /// 按下时指针的横坐标、各列的宽，上次报的这一列的宽：没变就不报，应用不用白白重新描述一遍。
    grab: Option<(f64, Rc<[f32]>, f32)>,
    hover: Spring,
    painted: u8,
}

fn divider<S: 'static>(
    column: usize,
    widths: Rc<[f32]>,
    on_resize: ResizeAction<S>,
    on_resized: Option<ResizeAction<S>>,
) -> Element<S> {
    Element::new(Divider {
        column,
        widths,
        on_resize,
        on_resized,
        grab: None,
        hover: Spring::new(0.0, SpringParams::FADE),
        painted: 0,
    })
}

impl<S: 'static> Widget<S> for Divider<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Divider<S> = newer(newer_widget);
        self.column = incoming.column;
        self.widths = incoming.widths;
        self.on_resize = incoming.on_resize;
        self.on_resized = incoming.on_resized;
        Change::NONE
    }

    fn layout(&mut self, _cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        constraints.max
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        if self.painted == 0 {
            return;
        }
        let bounds = cx.bounds;
        let thickness = cx.px(1.0).round().max(1.0) as i32;
        let length = (bounds.height as f32 * DIVIDER_LINE).round() as i32;
        let line = tondo::Rect::new(
            bounds.x + (bounds.width - thickness) / 2,
            bounds.y + (bounds.height - length) / 2,
            thickness,
            length,
        );
        let outline = cx.theme.palette.outline;
        painter.fill_rect(
            line,
            outline.with_alpha(outline.a * f32::from(self.painted) / 255.0),
        );
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        match *event {
            Event::Hovered(inside) => {
                if self.grab.is_none() {
                    self.hover.set_target(f64::from(u8::from(inside)));
                }
                Status::Ignored
            }
            Event::PointerPressed {
                x,
                button: PointerButton::Primary,
                ..
            } => {
                let width = self.widths[self.column];
                self.grab = Some((x, self.widths.clone(), width));
                self.hover.set_target(1.0);
                cx.capture_pointer();
                Status::Handled
            }
            Event::PointerMoved { x, .. } => match &mut self.grab {
                Some((from, widths, reported)) => {
                    let column = self.column;
                    let wanted = widths[column] + ((x - *from) / f64::from(cx.scale())) as f32;
                    let wanted = wanted.max(MIN_COLUMN_WIDTH);
                    if wanted != *reported {
                        *reported = wanted;
                        let mut next = widths.to_vec();
                        next[column] = wanted;
                        let action = self.on_resize.clone();
                        cx.update(|app| action(app, &next));
                    }
                    Status::Handled
                }
                None => Status::Ignored,
            },
            Event::PointerReleased { x, y, .. } => match self.grab.take() {
                Some((_, widths, reported)) => {
                    let inside = cx.bounds().contains(x, y);
                    self.hover.set_target(f64::from(u8::from(inside)));
                    // 最后报的那次（排版可能还没跟上）。
                    if let Some(resized) = self.on_resized.clone() {
                        let mut last = widths.to_vec();
                        last[self.column] = reported;
                        cx.update(|app| resized(app, &last));
                    }
                    Status::Handled
                }
                None => Status::Ignored,
            },
            _ => Status::Ignored,
        }
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.hover.step(seconds);
        let painted = (self.hover.value().clamp(0.0, 1.0) * 255.0).round() as u8;
        let change = Change::paint_if(&self.painted, &painted);
        self.painted = painted;
        Animation {
            change,
            running: !self.hover.is_settled(),
            ..Animation::IDLE
        }
    }

    fn pointer_shape(&self) -> PointerShape {
        PointerShape::ColumnResize
    }
}

crate::into_element!(generic Divider);
