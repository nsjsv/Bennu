//! 放不下时把按钮收进「更多」的一排（工具栏）：占剩下的、能缩的先缩到各自的下限；还不够，能收的从末尾起一个个收进
//! 最后面的「更多」，点它弹出收了的那些；收完还不够，能裁的从末尾起变窄，再占剩下的、能缩的也缩过下限：不压到旁边的东西上。
//! 收了哪些只有排版时知道，菜单打开时按那一份列。宽是零的项（没话说的状态、压没了的弹性空白）不占间隔。
//! 编辑工具栏时换成 [`drop_row`]：一样的排法，不收按钮，拖着的东西经过时报落在第几个后面。
//! 几个里选一个的（换看法的按钮）选着的那个底下垫着一块，换了就滑过去（[`OverflowRow::chosen`]）。

use std::cell::RefCell;
use std::rc::Rc;

use super::chosen_block::{BlockCard, ChosenBlock};
use super::layout::space;
use super::menu_button::menu_button;
use super::menu_item::MenuItem;
use super::tooltip::tooltip;
use crate::element::Element;
use crate::theme::Tone;
use crate::units::{fill, Constraints, Extent, Frame, Length};
use crate::widget::{newer, Animation, Change, Children, Event, EventCx, LayoutCx, Status, Widget};

/// 放不下时一项怎么让。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Yields {
    Never,
    /// 收按钮之前先缩，最窄这么宽（逻辑像素）。
    Shrinks(f32),
    /// 收进「更多」。
    Folds,
    /// 隔开两边的线：有一边（到下一条线、到头为止）收光了它也没有，不剩一根孤零零的。
    Divides,
    /// 能收的都收了还放不下时变窄。
    Narrows,
    /// 占剩下的宽，几个的话平分，最窄这么宽（逻辑像素）。
    Rest(f32),
}

/// 能缩的缩到比这还窄（逻辑像素）就不要了：里面连一个图标都露不全。
const SLIVER: f32 = 46.0;

type Folded = Rc<RefCell<Vec<usize>>>;
type Over<S> = Rc<dyn Fn(&mut S, usize)>;
type Left<S> = Rc<dyn Fn(&mut S)>;

pub struct OverflowRow<S: 'static> {
    /// 选着的那一项底下垫着的一块，各项，最后面是「更多」。
    children: Option<Vec<Element<S>>>,
    yields: Vec<Yields>,
    gap: f32,
    frame: Frame,
    chosen: Option<usize>,
    block: ChosenBlock,
    /// 上次垫着的那块多高（物理像素）：淡掉时照原样。
    block_height: f32,
    on_over: Option<Over<S>>,
    on_left: Option<Left<S>>,
    /// 收进「更多」的是第几项；菜单里的回调读的是同一份。
    folded: Folded,
}

/// `items` 排成一排，占满宽、上下居中。`more` 是「更多」那个按钮的样子，点了弹出 `menu` 给的菜单：交给它的是收进去的
/// 各项的序号；它只有图标，停一会儿说 `name`，读屏软件也念它。
pub fn overflow_row<S: 'static>(
    items: Vec<(Element<S>, Yields)>,
    more: impl Into<Element<S>>,
    name: impl Into<String>,
    menu: impl Fn(&S, &[usize]) -> Vec<MenuItem<S>> + 'static,
) -> OverflowRow<S> {
    let folded = Folded::default();
    let listed = Rc::clone(&folded);
    let more = menu_button(more, move |app| menu(app, &listed.borrow()));
    row_of(items, tooltip(more, name).into(), folded)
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

/// 挨着的几个里选一个，按内容宽。底下那块垫在第 `chosen` 个下面，那几个按钮用 [`crate::IconButton::chosen_in_row`]。
pub fn choice_row<S: 'static>(items: Vec<Element<S>>, chosen: Option<usize>) -> OverflowRow<S> {
    let items = items.into_iter().map(|item| (item, Yields::Never));
    let row = row_of(items.collect(), space(0.0, 0.0).into(), Folded::default());
    OverflowRow {
        frame: Frame::default(),
        ..row.chosen(chosen)
    }
}

fn row_of<S: 'static>(
    items: Vec<(Element<S>, Yields)>,
    more: Element<S>,
    folded: Folded,
) -> OverflowRow<S> {
    let (items, yields): (Vec<_>, Vec<_>) = items.into_iter().unzip();
    let block = Element::new(BlockCard(Tone::AccentSoft));
    OverflowRow {
        children: Some([block].into_iter().chain(items).chain([more]).collect()),
        yields,
        gap: 0.0,
        frame: Frame {
            width: fill(),
            ..Frame::default()
        },
        chosen: None,
        block: ChosenBlock::new(),
        block_height: 0.0,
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
        self.frame.height = height.into();
        self
    }

    /// 几个里选一个的那几项现在选着第几项：底下垫的那块由这一排画，换了选着的就滑过去，那几个按钮自己不画
    /// （[`crate::IconButton::chosen_in_row`]）。都没选着时没有。
    pub fn chosen(mut self, chosen: Option<usize>) -> Self {
        self.chosen = chosen;
        self
    }

    /// 拖着的东西离开了这一排、放下了。
    pub fn on_left(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_left = Some(Rc::new(action));
        self
    }
}

/// 排好的一排（物理像素）。
struct Arranged {
    /// 各项的左边和宽；`None` 是收进去了。
    items: Vec<Option<(f32, f32)>>,
    /// 「更多」的左边；没有收进去的就不出来。
    more: Option<f32>,
}

/// 从左往右一项项排着的一排，两项之间空 `gap`。
struct Line {
    gap: f32,
    x: f32,
}

impl Line {
    /// 排上宽 `width` 的一项，返回它的左边。零宽的（弹性空白、没话说的状态）不占间隔。
    fn put(&mut self, width: f32) -> f32 {
        if width <= 0.0 {
            return self.x;
        }
        if self.x > 0.0 {
            self.x += self.gap;
        }
        let left = self.x;
        self.x += width;
        left
    }
}

/// `natural` 是各项自己要多宽（占剩下的那几项不看），`least` 把下限换成物理像素。
fn arrange(
    yields: &[Yields],
    natural: &[f32],
    more: f32,
    gap: f32,
    room: f32,
    scale: f32,
) -> Arranged {
    let least = |yields: &Yields, natural: f32| match yields {
        Yields::Rest(least) => (least * scale).round(),
        Yields::Shrinks(least) => natural.min((least * scale).round()),
        Yields::Never | Yields::Folds | Yields::Divides | Yields::Narrows => natural,
    };
    let mut widths: Vec<Option<f32>> = yields
        .iter()
        .zip(natural)
        .map(|(yields, natural)| Some(least(yields, *natural)))
        .collect();
    let used = |widths: &[Option<f32>]| {
        let mut line = Line { gap, x: 0.0 };
        for width in widths.iter().flatten() {
            line.put(*width);
        }
        if widths.contains(&None) {
            line.put(more);
        }
        line.x
    };
    for index in (0..yields.len()).rev() {
        if used(&widths) <= room {
            break;
        }
        if yields[index] == Yields::Folds {
            widths[index] = None;
            drop_bare_dividers(yields, &mut widths);
        }
    }
    let narrows = |yields: &Yields| *yields == Yields::Narrows;
    let rests = |yields: &Yields| matches!(yields, Yields::Rest(_));
    let shrinks = |yields: &Yields| matches!(yields, Yields::Shrinks(_));
    for gives in [narrows as fn(&Yields) -> bool, rests, shrinks] {
        for index in (0..yields.len()).rev() {
            let over = used(&widths) - room;
            if over <= 0.0 {
                break;
            }
            if let (true, Some(width)) = (gives(&yields[index]), &mut widths[index]) {
                *width = (*width - over).max(0.0);
                if shrinks(&yields[index]) && *width < (SLIVER * scale).round() {
                    *width = 0.0;
                }
            }
        }
    }
    // 有富余时能缩的先长回自己那么宽，再剩下的才分给占剩下的。
    for (index, natural) in natural.iter().enumerate() {
        let spare = (room - used(&widths)).max(0.0);
        if let (Yields::Shrinks(_), Some(width)) = (yields[index], &mut widths[index]) {
            // 缩没了的不长回来。
            if *width > 0.0 {
                *width = natural.min(*width + spare);
            }
        }
    }
    let sharing = yields.iter().filter(|each| rests(each)).count();
    // 打头的占剩下的原来没有宽，分到了一些，它和后面那一项之间就多出一个间隔。
    let opening = yields.iter().zip(&widths);
    let mut opening = opening.take_while(|(_, width)| width.is_none_or(|width| width <= 0.0));
    let opened = match opening.any(|(yields, _)| rests(yields)) {
        true => gap,
        false => 0.0,
    };
    let share = ((room - used(&widths) - opened) / sharing as f32).max(0.0);
    let mut line = Line { gap, x: 0.0 };
    let items = yields
        .iter()
        .zip(&widths)
        .map(|(yields, width)| {
            let width = (*width)?;
            let left = line.put(width);
            match rests(yields) {
                true => {
                    line.x += share;
                    Some((left, width + share))
                }
                false => Some((left, width)),
            }
        })
        .collect();
    // 连「更多」自己都放不下时它也不出来。
    let more = (widths.contains(&None) && more <= room).then(|| line.put(more));
    Arranged { items, more }
}

/// 有一边收光了的线不占地方。
fn drop_bare_dividers(yields: &[Yields], widths: &mut [Option<f32>]) {
    let divides = |index: &usize| yields[*index] == Yields::Divides;
    let count = yields.len();
    for line in (0..count).filter(divides) {
        let all_folded = |side: &mut dyn Iterator<Item = usize>| {
            let mut side = side.take_while(|index| !divides(index)).peekable();
            side.peek().is_some() && side.all(|index| widths[index].is_none())
        };
        if all_folded(&mut (0..line).rev()) || all_folded(&mut (line + 1..count)) {
            widths[line] = Some(0.0);
        }
    }
}

impl<S: 'static> Widget<S> for OverflowRow<S> {
    /// 只摆各项，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: OverflowRow<S> = newer(newer_widget);
        // 开着的菜单在排版前就要按新的一份列：先接着现在收进去的，排版时再定。
        let still_folds = |index: &usize| incoming.yields.get(*index) == Some(&Yields::Folds);
        let folded = self.folded.take();
        *incoming.folded.borrow_mut() = folded.into_iter().filter(still_folds).collect();
        self.children = incoming.children;
        self.yields = incoming.yields;
        self.gap = incoming.gap;
        self.frame = incoming.frame;
        self.chosen = incoming.chosen;
        self.on_over = incoming.on_over;
        self.on_left = incoming.on_left;
        self.folded = incoming.folded;
        // 各项可能多了少了：重排一次。
        Change::LAYOUT
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        Children::New(self.children.take().expect("每份新描述都带着各项"))
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let own = constraints.max;
        let children = cx.children();
        let [block, ref items @ .., more] = children[..] else {
            unreachable!("垫着的那块和「更多」一直在");
        };
        let loose = Constraints::new(f32::INFINITY, own.height);
        let more_size = cx.measure(more, loose);
        let natural: Vec<f32> = items
            .iter()
            .zip(&self.yields)
            .map(|(item, yields)| match yields {
                Yields::Rest(_) => 0.0,
                Yields::Never
                | Yields::Shrinks(_)
                | Yields::Folds
                | Yields::Divides
                | Yields::Narrows => cx.measure(*item, loose).width.ceil(),
            })
            .collect();
        let arranged = arrange(
            &self.yields,
            &natural,
            more_size.width.ceil(),
            cx.px(self.gap).round(),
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
            .zip(self.yields.iter().zip(&natural))
            .map(|((item, place), (yields, natural))| {
                let width = place.map_or(0.0, |(_, width)| width);
                // 没变窄的照量出来的那样排：正从旁边撑出来的那一段报的是撑到一半的宽，照它收窄，里面的字就省略了。
                let whole = width == *natural && !matches!(yields, Yields::Rest(_));
                let room = if whole { f32::INFINITY } else { width };
                cx.measure(*item, Constraints::new(room, own.height))
            })
            .collect();
        let content = sizes
            .iter()
            .map(|size| size.height)
            .fold(more_size.height, f32::max);
        let ends = arranged.items.iter().flatten();
        let width = ends.map(|(left, width)| left + width).fold(0.0, f32::max);
        let size = constraints.fit(self.frame, Extent::new(width, content), cx.scale());
        let height = size.height;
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
        let chosen = self.chosen.and_then(|chosen| {
            let (left, width) = arranged.items[chosen]?;
            Some((items[chosen], left.round(), width, sizes[chosen].height))
        });
        let (left, right) = match chosen {
            Some((item, left, width, _)) => self.block.follow(item, left, left + width),
            None => self.block.leave(),
        };
        if let Some((.., tall)) = chosen {
            self.block_height = tall;
        }
        cx.fade(block, self.block.opacity());
        cx.measure(block, Constraints::tight(right - left, self.block_height));
        cx.place(block, left, middle(self.block_height));
        if !self.block.is_settled() {
            cx.animate();
        }
        let folded = arranged.items.iter().enumerate();
        *self.folded.borrow_mut() = folded
            .filter_map(|(index, place)| place.is_none().then_some(index))
            .collect();
        // 收进去的定下来了，开着的菜单照着它再列一次。
        cx.measure(more, Constraints::new(more_size.width, own.height));
        size
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let change = match self.block.step(seconds) {
            true => Change::LAYOUT,
            false => Change::NONE,
        };
        Animation {
            change,
            running: !self.block.is_settled(),
            ..Animation::IDLE
        }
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
    const GAP: f32 = 4.0;

    fn arranged(yields: &[Yields], natural: &[f32], room: f32) -> Arranged {
        arrange(yields, natural, MORE, GAP, room, 1.0)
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

    /// 占剩下的缩没了还放不下：能缩的也缩过下限，不压到右边的窗口按钮上。
    #[test]
    fn what_shrinks_gives_up_its_least_width_before_it_sticks_out() {
        use Yields::{Folds, Rest, Shrinks};
        let yields = [Folds, Rest(200.0), Shrinks(140.0), Folds];
        let natural = [30.0, 0.0, 220.0, 30.0];
        for room in [173.0, 90.0, SLIVER + GAP + MORE] {
            let tight = arranged(&yields, &natural, room);
            assert_eq!(tight.items[2], Some((0.0, room - MORE - GAP)));
            assert_eq!(tight.more, Some(room - MORE), "「更多」贴着右边");
        }
        for room in [SLIVER + GAP + MORE - 1.0, MORE + GAP, MORE] {
            let none = arranged(&yields, &natural, room);
            assert_eq!(none.items[2].map(|(_, width)| width), Some(0.0));
            assert!(none.more.is_some_and(|more| more + MORE <= room));
        }
        assert_eq!(arranged(&yields, &natural, MORE - 1.0).more, None);
    }

    /// 打头的空白把后面的推到最右边，正好贴着边，不顶出去。
    #[test]
    fn space_at_the_start_pushes_the_rest_to_the_very_end() {
        use Yields::{Never, Rest};
        let pushed = arranged(&[Rest(0.0), Never], &[0.0, 60.0], 200.0);
        assert_eq!(pushed.items[1], Some((140.0, 60.0)));
    }

    /// 线后面的按钮收光了，线也没有；还剩一个就还在。
    #[test]
    fn a_divider_goes_with_the_last_button_beside_it() {
        use Yields::{Divides, Folds, Never};
        let yields = [Never, Divides, Folds, Folds];
        let natural = [100.0, 1.0, 40.0, 40.0];
        let all = arranged(&yields, &natural, 193.0);
        assert_eq!(all.more, None);
        assert_eq!(all.items[1], Some((104.0, 1.0)));

        let one = arranged(&yields, &natural, 185.0);
        assert_eq!(one.items[3], None);
        assert_eq!(one.items[1], Some((104.0, 1.0)));

        let none = arranged(&yields, &natural, 150.0);
        assert_eq!(none.items[2..], [None, None]);
        assert_eq!(none.items[1], Some((100.0, 0.0)));
        assert_eq!(none.more, Some(104.0), "线不占地方，也不占间隔");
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
}
