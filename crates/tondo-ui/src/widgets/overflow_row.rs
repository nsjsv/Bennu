//! 放不下时把按钮收进「更多」的一排（工具栏）：占剩下的、能缩的先缩到各自的下限；还不够，能收的从末尾起一个个收进
//! 最后面的「更多」，点它弹出收了的那些；收完还不够，能裁的从末尾起变窄，最后占剩下的也缩过下限：不压到旁边的东西上。
//! 收了哪些只有排版时知道，菜单打开时按那一份列。宽是零的项（没话说的状态、压没了的弹性空白）不占间隔。
//!
//! 挨着的按钮能连成一组（[`OverflowRow::grouped`]）：底下垫一整块圆角的底，中间隔着别的就断开。编辑工具栏时换成
//! [`drop_row`]：一样的排法，不收按钮，拖着的东西经过时报落在第几个后面。

use std::cell::RefCell;
use std::rc::Rc;

use tondo::{Painter, Rect};

use super::layout::space;
use super::menu_button::menu_button;
use super::menu_item::MenuItem;
use super::text_input;
use crate::element::Element;
use crate::units::{fill, Constraints, Extent, Frame, Length};
use crate::widget::{newer, Change, Children, Event, EventCx, LayoutCx, PaintCx, Status, Widget};

/// 一组按钮的底比按钮四周大多少，组里两个按钮之间空多少（逻辑像素）。底和旁边的输入框一样高，按钮矮一截。
const GROUP_INSET: f32 = 3.0;
const GROUP_GAP: f32 = 2.0;

/// 放不下时一项怎么让。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Yields {
    Never,
    /// 收按钮之前先缩，最窄这么宽（逻辑像素）。
    Shrinks(f32),
    /// 收进「更多」。
    Folds,
    /// 能收的都收了还放不下时变窄。
    Narrows,
    /// 占剩下的宽，几个的话平分，最窄这么宽（逻辑像素）。
    Rest(f32),
}

type Folded = Rc<RefCell<Vec<usize>>>;
type Over<S> = Rc<dyn Fn(&mut S, usize)>;
type Left<S> = Rc<dyn Fn(&mut S)>;

pub struct OverflowRow<S: 'static> {
    /// 最前面是垫在按钮底下的那一层，最后面是「更多」，中间是各项。
    children: Option<Vec<Element<S>>>,
    yields: Vec<Yields>,
    /// 各项是不是连成一组的按钮；空的是不分组。
    buttons: Vec<bool>,
    gap: f32,
    height: Length,
    on_over: Option<Over<S>>,
    on_left: Option<Left<S>>,
    /// 收进「更多」的是第几项；菜单里的回调读的是同一份。
    folded: Folded,
}

/// `items` 排成一排，占满宽、上下居中。`more` 是「更多」那个按钮的样子，点了弹出 `menu` 给的菜单：交给它的是收进去的
/// 各项的序号。
pub fn overflow_row<S: 'static>(
    items: Vec<(Element<S>, Yields)>,
    more: impl Into<Element<S>>,
    menu: impl Fn(&S, &[usize]) -> Vec<MenuItem<S>> + 'static,
) -> OverflowRow<S> {
    let folded = Folded::default();
    let listed = Rc::clone(&folded);
    let more = menu_button(more, move |app| menu(app, &listed.borrow()));
    row_of(items, more.into(), folded)
}

/// 编辑着的一排：摆法和 [`overflow_row`] 一样，`items` 里没有要收的（[`Yields::Folds`]）。拖着的东西经过时调 `on_over`，
/// 给的是中线在指针左边的有几项：放下就插在这么多项后面。
pub fn drop_row<S: 'static>(
    items: Vec<(Element<S>, Yields)>,
    on_over: impl Fn(&mut S, usize) + 'static,
) -> OverflowRow<S> {
    OverflowRow {
        on_over: Some(Rc::new(on_over)),
        ..row_of(items, space(0.0, 0.0).into(), Folded::default())
    }
}

fn row_of<S: 'static>(
    items: Vec<(Element<S>, Yields)>,
    more: Element<S>,
    folded: Folded,
) -> OverflowRow<S> {
    let (items, yields): (Vec<_>, Vec<_>) = items.into_iter().unzip();
    let grounds = Element::new(GroupGrounds::default());
    let children = std::iter::once(grounds).chain(items).chain([more]);
    OverflowRow {
        children: Some(children.collect()),
        yields,
        buttons: Vec::new(),
        gap: 0.0,
        height: Length::Hug,
        on_over: None,
        on_left: None,
        folded,
    }
}

impl<S: 'static> OverflowRow<S> {
    pub fn gap(mut self, logical: f32) -> Self {
        self.gap = logical;
        self
    }

    /// 平时按内容高；接拖着的东西时占满，经过哪里都算。
    pub fn height(mut self, height: impl Into<Length>) -> Self {
        self.height = height.into();
        self
    }

    /// 挨着的按钮连成一组，`buttons` 说每一项是不是按钮；「更多」也算。
    pub fn grouped(mut self, buttons: Vec<bool>) -> Self {
        self.buttons = buttons;
        self
    }

    /// 拖着的东西离开了这一排、放下了。
    pub fn on_left(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_left = Some(Rc::new(action));
        self
    }
}

/// 几组按钮底下垫的那一层：各组左右两边在哪（物理像素，从这一排的左边量起），排版时由 [`OverflowRow`] 填。新描述
/// 还没排过，是 `None`：照旧是原来那几块，不为它重画。
#[derive(Default)]
struct GroupGrounds {
    spans: Option<Vec<(i32, i32)>>,
}

impl<S: 'static> Widget<S> for GroupGrounds {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: GroupGrounds = newer(newer_widget);
        if incoming.spans.is_none() {
            return Change::NONE;
        }
        let change = Change::paint_if(&self.spans, &incoming.spans);
        *self = incoming;
        change
    }

    fn layout(&mut self, _cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        constraints.max
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let radius = cx.px(cx.theme.radius.control);
        for (left, right) in self.spans.iter().flatten() {
            let ground = Rect::new(
                cx.bounds.x + left,
                cx.bounds.y,
                right - left,
                cx.bounds.height,
            );
            painter.fill_rounded_rect(ground, radius, cx.theme.palette.high);
        }
    }
}

/// 排好的一排（物理像素）。
struct Arranged {
    /// 各项的左边和宽；`None` 是收进去了。
    items: Vec<Option<(f32, f32)>>,
    /// 「更多」的左边；没有收进去的就不出来。
    more: Option<f32>,
    /// 各组按钮的底左右两边在哪。
    groups: Vec<(f32, f32)>,
}

/// 各处空多少（物理像素）。
#[derive(Clone, Copy)]
struct Spacing {
    /// 两样东西之间；一组按钮从它的底量起。
    gap: f32,
    inset: f32,
    within: f32,
}

/// 从左往右一项项排着的一排。
struct Line {
    spacing: Spacing,
    x: f32,
    /// 上一个占地方的是不是按钮。
    last: Option<bool>,
    /// 上一个占地方的后面有过不是按钮的项（零宽的弹性空白、没话说的状态）：组到这里断开。
    broken: bool,
    groups: Vec<(f32, f32)>,
}

impl Line {
    fn new(spacing: Spacing) -> Self {
        Self {
            spacing,
            x: 0.0,
            last: None,
            broken: false,
            groups: Vec::new(),
        }
    }

    /// 排上宽 `width` 的一项，返回它的左边。
    fn put(&mut self, width: f32, button: bool) -> f32 {
        if width <= 0.0 {
            self.broken |= !button;
            return self.x;
        }
        let Spacing { gap, inset, within } = self.spacing;
        let edge = |button: bool| if button { inset } else { 0.0 };
        let joined = button && self.last == Some(true) && !self.broken;
        self.x += match self.last {
            Some(_) if joined => within,
            Some(last) => edge(last) + gap + edge(button),
            None => edge(button),
        };
        let left = self.x;
        self.x += width;
        if joined {
            let (_, right) = self.groups.last_mut().expect("连着的前面有一组");
            *right = self.x + inset;
        } else if button {
            self.groups.push((left - inset, self.x + inset));
        }
        self.last = Some(button);
        self.broken = false;
        left
    }

    /// 排到这里一共多宽。
    fn width(&self) -> f32 {
        match self.last {
            Some(true) => self.x + self.spacing.inset,
            Some(false) | None => self.x,
        }
    }
}

/// `natural` 是各项自己要多宽（占剩下的那几项不看），`least` 把下限换成物理像素。`buttons` 说各项、最后的「更多」是不是
/// 连成一组的按钮。
fn arrange(
    yields: &[Yields],
    natural: &[f32],
    (more, more_button): (f32, bool),
    buttons: &[bool],
    spacing: Spacing,
    room: f32,
    scale: f32,
) -> Arranged {
    let least = |yields: &Yields, natural: f32| match yields {
        Yields::Rest(least) => (least * scale).round(),
        Yields::Shrinks(least) => natural.min((least * scale).round()),
        Yields::Never | Yields::Folds | Yields::Narrows => natural,
    };
    let mut widths: Vec<Option<f32>> = yields
        .iter()
        .zip(natural)
        .map(|(yields, natural)| Some(least(yields, *natural)))
        .collect();
    let used = |widths: &[Option<f32>]| {
        let mut line = Line::new(spacing);
        for (width, button) in widths.iter().zip(buttons) {
            if let Some(width) = width {
                line.put(*width, *button);
            }
        }
        if widths.contains(&None) {
            line.put(more, more_button);
        }
        line.width()
    };
    for index in (0..yields.len()).rev() {
        if used(&widths) <= room {
            break;
        }
        if yields[index] == Yields::Folds {
            widths[index] = None;
        }
    }
    let narrows = |yields: &Yields| *yields == Yields::Narrows;
    let rests = |yields: &Yields| matches!(yields, Yields::Rest(_));
    for gives in [narrows as fn(&Yields) -> bool, rests] {
        for index in (0..yields.len()).rev() {
            let over = used(&widths) - room;
            if over <= 0.0 {
                break;
            }
            if let (true, Some(width)) = (gives(&yields[index]), &mut widths[index]) {
                *width = (*width - over).max(0.0);
            }
        }
    }
    // 有富余时能缩的先长回自己那么宽，再剩下的才分给占剩下的。
    for (index, natural) in natural.iter().enumerate() {
        let spare = (room - used(&widths)).max(0.0);
        if let (Yields::Shrinks(_), Some(width)) = (yields[index], &mut widths[index]) {
            *width = natural.min(*width + spare);
        }
    }
    let sharing = yields.iter().filter(|each| rests(each)).count();
    let share = ((room - used(&widths)) / sharing as f32).max(0.0);
    let mut line = Line::new(spacing);
    let items = yields
        .iter()
        .zip(&widths)
        .zip(buttons)
        .map(|((yields, width), button)| {
            let width = (*width)?;
            let left = line.put(width, *button);
            match rests(yields) {
                true => {
                    line.x += share;
                    Some((left, width + share))
                }
                false => Some((left, width)),
            }
        })
        .collect();
    let more = widths.contains(&None).then(|| line.put(more, more_button));
    Arranged {
        items,
        more,
        groups: line.groups,
    }
}

impl<S: 'static> Widget<S> for OverflowRow<S> {
    /// 只摆各项，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: OverflowRow<S> = newer(newer_widget);
        self.children = incoming.children;
        self.yields = incoming.yields;
        self.buttons = incoming.buttons;
        self.gap = incoming.gap;
        self.height = incoming.height;
        self.on_over = incoming.on_over;
        self.on_left = incoming.on_left;
        self.folded = incoming.folded;
        // 各项可能多了少了，新的菜单读的也是新的那一份：重排一次。
        Change::LAYOUT
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        Children::New(self.children.take().expect("每份新描述都带着各项"))
    }

    fn frame(&self) -> Frame {
        Frame {
            width: fill(),
            height: self.height,
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let own = constraints.max;
        let children = cx.children();
        let [grounds, ref items @ .., more] = children[..] else {
            unreachable!("垫的底、「更多」一直在");
        };
        let grouped = !self.buttons.is_empty();
        let buttons = match grouped {
            true => self.buttons.clone(),
            false => vec![false; items.len()],
        };
        let spacing = Spacing {
            gap: cx.px(self.gap).round(),
            inset: cx.px(GROUP_INSET).round(),
            within: cx.px(GROUP_GAP).round(),
        };
        // 组里的按钮比它们的底矮一截。
        let ground = cx.px(text_input::HEIGHT).round();
        let tallest = |button: bool| match button {
            true => ground - 2.0 * spacing.inset,
            false => own.height,
        };
        let loose = |button: bool| Constraints::new(f32::INFINITY, tallest(button));
        let more_size = cx.measure(more, loose(grouped));
        let natural: Vec<f32> = items
            .iter()
            .zip(&self.yields)
            .zip(&buttons)
            .map(|((item, yields), button)| match yields {
                Yields::Rest(_) => 0.0,
                Yields::Never | Yields::Shrinks(_) | Yields::Folds | Yields::Narrows => {
                    cx.measure(*item, loose(*button)).width.ceil()
                }
            })
            .collect();
        let arranged = arrange(
            &self.yields,
            &natural,
            (more_size.width.ceil(), grouped),
            &buttons,
            spacing,
            own.width,
            cx.scale(),
        );
        let shown = arranged.items.iter().map(Option::is_some);
        let shown: Vec<bool> = shown.chain([arranged.more.is_some()]).collect();
        for (child, shown) in children[1..].iter().zip(shown) {
            cx.inert(*child, !shown);
            cx.fade(*child, f32::from(u8::from(shown)));
        }
        let sizes: Vec<Extent> = items
            .iter()
            .zip(&arranged.items)
            .zip(&buttons)
            .map(|((item, place), button)| {
                let width = place.map_or(0.0, |(_, width)| width);
                cx.measure(*item, Constraints::new(width, tallest(*button)))
            })
            .collect();
        let spans: Vec<(i32, i32)> = arranged
            .groups
            .iter()
            .map(|(left, right)| (*left as i32, *right as i32))
            .collect();
        let ground_height = if spans.is_empty() { 0.0 } else { ground };
        let content = sizes
            .iter()
            .map(|size| size.height)
            .fold(more_size.height.max(ground_height), f32::max);
        let frame = Widget::<S>::frame(self);
        let height = constraints
            .fit(frame, Extent::new(own.width, content), cx.scale())
            .height;
        let middle = |inside: f32| ((height - inside) / 2.0).round();
        for ((item, place), size) in items.iter().zip(&arranged.items).zip(&sizes) {
            let left = place.map_or(0.0, |(left, _)| left);
            cx.place(*item, left.round(), middle(size.height));
        }
        cx.place(
            more,
            arranged.more.unwrap_or(0.0).round(),
            middle(more_size.height),
        );
        let grounds = cx.update_child(grounds, Element::new(GroupGrounds { spans: Some(spans) }));
        cx.measure(grounds, Constraints::tight(own.width, ground_height));
        cx.place(grounds, 0.0, middle(ground_height));
        let folded = arranged.items.iter().enumerate();
        *self.folded.borrow_mut() = folded
            .filter_map(|(index, place)| place.is_none().then_some(index))
            .collect();
        Extent::new(own.width, height)
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        match (event, &self.on_over, &self.on_left) {
            (Event::CarryOver { x, .. }, Some(on_over), _) => {
                let children = cx.tree.children(cx.node);
                let before = children[1..children.len() - 1]
                    .iter()
                    .filter(|item| {
                        let bounds = cx.tree.bounds(**item);
                        f64::from(bounds.x) + f64::from(bounds.width) / 2.0 < *x
                    })
                    .count();
                let on_over = Rc::clone(on_over);
                cx.update(|app| on_over(app, before));
                Status::Handled
            }
            (Event::CarryLeft, _, Some(on_left)) => {
                let on_left = Rc::clone(on_left);
                cx.update(|app| on_left(app));
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }
}

crate::into_element!(generic OverflowRow);

#[cfg(test)]
mod tests {
    use super::*;

    const MORE: f32 = 30.0;
    const SPACING: Spacing = Spacing {
        gap: 4.0,
        inset: 3.0,
        within: 2.0,
    };

    fn arranged(yields: &[Yields], natural: &[f32], room: f32) -> Arranged {
        let buttons = vec![false; yields.len()];
        arrange(yields, natural, (MORE, false), &buttons, SPACING, room, 1.0)
    }

    /// 都是 30 宽的按钮、中间一条 1 宽的分隔。
    fn grouped(kinds: &str, room: f32) -> Arranged {
        let of = |kind: char| match kind {
            '键' => (Yields::Folds, 30.0, true),
            '线' => (Yields::Never, 1.0, false),
            '空' => (Yields::Rest(0.0), 0.0, false),
            other => unreachable!("{other}"),
        };
        let (mut yields, mut natural, mut buttons) = (Vec::new(), Vec::new(), Vec::new());
        for (each, width, button) in kinds.chars().map(of) {
            yields.push(each);
            natural.push(width);
            buttons.push(button);
        }
        arrange(
            &yields,
            &natural,
            (MORE, true),
            &buttons,
            SPACING,
            room,
            1.0,
        )
    }

    /// 放得下时占剩下的那一项占满；窄了先缩它，缩到底才从末尾起收按钮，收了多少「更多」都放得下。
    #[test]
    fn the_rest_shrinks_before_buttons_fold_from_the_end() {
        use Yields::{Folds, Never, Rest};
        let yields = [Folds, Rest(200.0), Never, Folds, Folds];
        let natural = [30.0, 0.0, 100.0, 30.0, 30.0];
        let wide = arranged(&yields, &natural, 500.0);
        assert_eq!(wide.items[1], Some((34.0, 294.0)));
        assert_eq!(wide.more, None);

        let least = arranged(&yields, &natural, 406.0);
        assert_eq!(least.items[1], Some((34.0, 200.0)));
        assert_eq!(least.more, None);

        let narrow = arranged(&yields, &natural, 405.0);
        assert_eq!(narrow.items[3..], [None, None], "「更多」自己也要地方");
        assert_eq!(narrow.more, Some(375.0));
        assert_eq!(narrow.items[1], Some((34.0, 233.0)));
    }

    /// 能缩的先缩到下限再收按钮；收完还放不下，占剩下的缩过下限，不排到外面去。
    #[test]
    fn everything_stays_inside_however_narrow_it_gets() {
        use Yields::{Folds, Rest, Shrinks};
        let yields = [Rest(200.0), Shrinks(140.0), Folds];
        let natural = [0.0, 220.0, 30.0];
        let roomy = arranged(&yields, &natural, 458.0);
        assert_eq!(roomy.items[..2], [Some((0.0, 200.0)), Some((204.0, 220.0))]);

        let shrunk = arranged(&yields, &natural, 398.0);
        assert_eq!(shrunk.items[1], Some((204.0, 160.0)));
        assert_eq!(shrunk.more, None);

        let least = arranged(&yields, &natural, 300.0);
        assert_eq!(least.items[..2], [Some((0.0, 122.0)), Some((126.0, 140.0))]);
        assert_eq!(least.more, Some(270.0));
    }

    /// 按钮收完还放不下才裁文字；没话说的（零宽）不占间隔。
    #[test]
    fn text_narrows_only_after_every_button_folded_and_empty_items_take_no_gap() {
        use Yields::{Folds, Narrows};
        let yields = [Folds, Narrows, Narrows];
        let fits = arranged(&yields, &[30.0, 0.0, 100.0], 134.0);
        assert_eq!(fits.items[2], Some((34.0, 100.0)));

        let cut = arranged(&yields, &[30.0, 0.0, 100.0], 94.0);
        assert_eq!(cut.items[0], None);
        assert_eq!(cut.items[2], Some((0.0, 60.0)));
        assert_eq!(cut.more, Some(64.0));
    }

    /// 挨着的按钮垫一整块底，隔着分隔、弹性空白就断开；两组之间从底的边上量起。
    #[test]
    fn neighbouring_buttons_share_a_ground_until_something_comes_between() {
        let row = grouped("键键线键", 500.0);
        assert_eq!(row.groups, [(0.0, 68.0), (77.0, 113.0)]);
        assert_eq!(row.items[2], Some((72.0, 1.0)), "离两边的底一样远");

        let spread = grouped("键空键", 200.0);
        assert_eq!(spread.groups, [(0.0, 36.0), (164.0, 200.0)]);
    }

    /// 收了按钮，「更多」接在剩下的后面；一组全收了，它自己一块。底一直不出这一排。
    #[test]
    fn the_more_button_joins_the_buttons_it_follows() {
        let whole = grouped("键键键线键", 145.0);
        assert_eq!((whole.groups.len(), whole.more), (2, None));

        // 「更多」和收掉的那个一样宽，得再收一个；分隔前后还是两块。
        let folded = grouped("键键键线键", 144.9);
        assert_eq!(folded.more, Some(80.0));
        assert_eq!(folded.groups, [(0.0, 68.0), (77.0, 113.0)]);

        let joined = grouped("键键键", 99.9);
        assert_eq!(
            (joined.more, joined.groups),
            (Some(35.0), vec![(0.0, 68.0)])
        );
    }
}
