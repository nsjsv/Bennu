//! 竖着一列会多会少的东西（任务的卡片、对话框里跟着出现的几行、设置里的一项项）：来了的撑开、淡入，没了的在原地收起、淡掉，
//! 别的跟着让开、补上。应用只说现在有哪些；会来会走的给一个 key，一直都在的不用给。占满给它的宽。

use std::collections::HashMap;

use super::comings::Comings;
use super::layout::{container, rule};
use super::sliding::{sliding, Shows};
use super::unfold::unfold;
use crate::element::{hash_key, Element, Key};
use crate::units::{fill, Axis, Constraints, Edges, Extent, Frame, Length};
use crate::widget::{newer, Animation, Change, Children, LayoutCx, Slot, Widget};

pub struct Gathering<S: 'static> {
    items: Vec<(Key, Element<S>)>,
    comings: Comings<()>,
    gap: f32,
    /// 两个中间的细线两头缩进多少；没有线的是 `None`。
    divider: Option<f32>,
}

/// 每个都按自己的内容高排，不管窗口放不放得下：排不下时先让的（[`Length::Shrink`]）放在外面那一列里。
pub fn gathering<S: 'static>(items: Vec<Element<S>>) -> Gathering<S> {
    let yields = |item: &Element<S>| item.widget.frame().height == Length::Shrink;
    debug_assert!(!items.iter().any(yields), "放在这里就不会让了");
    // 没给 key 的、重了的（两个动作叫一样的名字）按是同样的里第几个分开。
    let mut seen: HashMap<Option<Key>, usize> = HashMap::new();
    let keyed = |item: Element<S>| {
        let nth = seen.entry(item.key).or_default();
        *nth += 1;
        (hash_key(&(item.key, *nth)), item)
    };
    let items: Vec<(Key, Element<S>)> = items.into_iter().map(keyed).collect();
    Gathering {
        comings: Comings::here(items.iter().map(|(key, _)| (*key, ()))),
        items,
        gap: 0.0,
        divider: None,
    }
}

impl<S: 'static> Gathering<S> {
    /// 两个之间隔多远（逻辑像素）。
    pub fn gap(mut self, logical: f32) -> Self {
        self.gap = logical;
        self
    }

    /// 相邻两个中间画一条细线，两头缩进 `inset`（逻辑像素），离上下两个都是 `gap`。线算它下面那一个的，跟着一起来去。
    pub fn divided(mut self, inset: f32) -> Self {
        self.divider = Some(inset);
        self
    }

    /// 第 `index` 个上面带着线：头一个的收着，前面来了别的再撑开。
    fn under_line(&self, index: usize, item: Element<S>) -> Element<S> {
        let Some(inset) = self.divider else {
            return item;
        };
        let line = (index > 0).then(|| {
            let around = Edges {
                left: inset,
                right: inset,
                bottom: self.gap,
                ..Edges::ZERO
            };
            container(rule()).padding(around).width(fill()).into()
        });
        crate::column![unfold(line), item].width(fill()).into()
    }
}

impl<S: 'static> Widget<S> for Gathering<S> {
    /// 只摆子控件，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Gathering<S> = newer(newer_widget);
        let change = Change::layout_if(&self.gap, &incoming.gap);
        self.gap = incoming.gap;
        self.divider = incoming.divider;
        self.items = incoming.items;
        let now = self.items.iter().map(|(key, _)| (*key, ())).collect();
        match self.comings.turn_to(now, |(), ()| {}) {
            true => Change::LAYOUT | Change::ANIMATE,
            false => change,
        }
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let mut items = std::mem::take(&mut self.items).into_iter().enumerate();
        let seats = self.comings.seats().iter().map(|seat| {
            let item = match seat.leaving {
                true => None,
                false => items
                    .next()
                    .map(|(index, (_, item))| self.under_line(index, item)),
            };
            let mut slot = sliding(Axis::Vertical, Shows::Head, item);
            slot.key = Some(seat.key);
            slot
        });
        Children::New(seats.collect())
    }

    fn frame(&self) -> Frame {
        Frame {
            width: fill(),
            height: Length::Hug,
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let mut slots = cx.children();
        if let Some(kept) = self.comings.drop_gone() {
            slots = kept.into_iter().map(|index| slots[index]).collect();
            cx.set_children(slots.iter().copied().map(Slot::Keep).collect());
        }
        let width = constraints
            .inside(Widget::<S>::frame(self), cx.scale())
            .max
            .width;
        let gap = cx.px(self.gap);
        let (mut y, mut ahead) = (0.0_f32, 0.0_f32);
        for (slot, seat) in slots.into_iter().zip(self.comings.seats()) {
            let open = seat.open();
            let room = Constraints {
                min: Extent::new(width, 0.0),
                max: Extent::new(width, f32::INFINITY),
            };
            let mut height = cx.measure(slot, room).height;
            if open < 1.0 {
                let whole = Extent::new(width, height);
                height = (height * open).round();
                let min = Extent::new(width, height);
                cx.measure(slot, Constraints { min, max: whole });
            }
            // 前面一个都还没撑开的，前面不空。
            y += gap * open * ahead.min(1.0);
            ahead += open;
            cx.place(slot, 0.0, y.round());
            // 走到一半就不透明：后一半只看它把别的推开。
            cx.fade(slot, ((2.0 * open).min(1.0) * 255.0).round() / 255.0);
            y += height;
        }
        Extent::new(width, y.round())
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let change = match self.comings.step(seconds) {
            true => Change::LAYOUT,
            false => Change::NONE,
        };
        Animation {
            change,
            running: !self.comings.is_settled(),
            ..Animation::IDLE
        }
    }
}

crate::into_element!(generic Gathering);
