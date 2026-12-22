//! 放不下时把按钮收进「更多」的一排（工具栏）：占剩下的、能缩的先缩到各自的下限；还不够，能收的从末尾起一个个收进
//! 最后面的「更多」，点它弹出收了的那些；收完还不够，能裁的从末尾起变窄，最后占剩下的也缩过下限：不压到旁边的东西上。
//! 收了哪些只有排版时知道，菜单打开时按那一份列。宽是零的项（没话说的状态、压没了的弹性空白）不占间隔。

use std::cell::RefCell;
use std::rc::Rc;

use super::menu_button::menu_button;
use super::menu_item::MenuItem;
use crate::element::Element;
use crate::units::{fill, Constraints, Extent, Frame, Length};
use crate::widget::{newer, Change, Children, LayoutCx, Widget};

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

pub struct OverflowRow<S: 'static> {
    children: Option<Vec<Element<S>>>,
    yields: Vec<Yields>,
    gap: f32,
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
    let (mut children, yields): (Vec<_>, Vec<_>) = items.into_iter().unzip();
    let folded = Folded::default();
    let listed = Rc::clone(&folded);
    children.push(menu_button(more, move |app| menu(app, &listed.borrow())).into());
    OverflowRow {
        children: Some(children),
        yields,
        gap: 0.0,
        folded,
    }
}

impl<S: 'static> OverflowRow<S> {
    pub fn gap(mut self, logical: f32) -> Self {
        self.gap = logical;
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
        Yields::Never | Yields::Folds | Yields::Narrows => natural,
    };
    let mut widths: Vec<Option<f32>> = yields
        .iter()
        .zip(natural)
        .map(|(yields, natural)| Some(least(yields, *natural)))
        .collect();
    let used = |widths: &[Option<f32>]| {
        let folds = widths.contains(&None).then_some(more);
        let shown = widths.iter().copied().flatten().chain(folds);
        let (total, count) = shown
            .filter(|width| *width > 0.0)
            .fold((0.0, 0), |(total, count), width| (total + width, count + 1));
        total + gap * (count as f32 - 1.0).max(0.0)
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
    let mut x = 0.0;
    let mut step = |width: f32, spaced: bool| {
        if spaced && x > 0.0 {
            x += gap;
        }
        let left = x;
        x += width;
        left
    };
    let items = yields
        .iter()
        .zip(&widths)
        .map(|(yields, width)| {
            let width = (*width)?;
            let left = step(width, width > 0.0);
            match rests(yields) {
                true => {
                    step(share, false);
                    Some((left, width + share))
                }
                false => Some((left, width)),
            }
        })
        .collect();
    let more = widths.contains(&None).then(|| step(more, true));
    Arranged { items, more }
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
        self.gap = incoming.gap;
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
            height: Length::Hug,
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let own = constraints.max;
        let loose = Constraints::new(f32::INFINITY, own.height);
        let children = cx.children();
        let (&more, items) = children.split_last().expect("「更多」一直在");
        let more_size = cx.measure(more, loose);
        let natural: Vec<f32> = items
            .iter()
            .zip(&self.yields)
            .map(|(item, yields)| match yields {
                Yields::Rest(_) => 0.0,
                Yields::Never | Yields::Shrinks(_) | Yields::Folds | Yields::Narrows => {
                    cx.measure(*item, loose).width.ceil()
                }
            })
            .collect();
        let gap = cx.px(self.gap).round();
        let (scale, more_width) = (cx.scale(), more_size.width.ceil());
        let arranged = arrange(&self.yields, &natural, more_width, gap, own.width, scale);
        let shown = arranged.items.iter().map(Option::is_some);
        let shown: Vec<bool> = shown.chain([arranged.more.is_some()]).collect();
        for (child, shown) in children.iter().zip(shown) {
            cx.inert(*child, !shown);
            cx.fade(*child, f32::from(u8::from(shown)));
        }
        let sizes: Vec<Extent> = items
            .iter()
            .zip(&arranged.items)
            .map(|(item, place)| {
                let width = place.map_or(0.0, |(_, width)| width);
                cx.measure(*item, Constraints::new(width, own.height))
            })
            .collect();
        let height = sizes
            .iter()
            .map(|size| size.height)
            .fold(more_size.height, f32::max)
            .clamp(constraints.min.height, own.height);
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
        let folded = arranged.items.iter().enumerate();
        *self.folded.borrow_mut() = folded
            .filter_map(|(index, place)| place.is_none().then_some(index))
            .collect();
        Extent::new(own.width, height)
    }
}

crate::into_element!(generic OverflowRow);

#[cfg(test)]
mod tests {
    use super::*;

    const GAP: f32 = 4.0;
    const MORE: f32 = 30.0;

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
