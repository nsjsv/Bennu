//! 只排露出来的那些的控件（长文章，[`crate::Widget::unfold`]）：每次排完版、定范围之前告诉它露着的是哪一截，新露出来的
//! 排好了高会变，外面的滚动区跟着挪，看着的不动，再排一遍。

use std::ops::Range;

use super::{NodeId, Tree};
use crate::widget::{Change, Overflow, Shared};

impl<S: 'static> Tree<S> {
    /// `id` 只排露出来的那些（[`crate::LayoutCx::unfold_in_sight`]）。
    pub(crate) fn unfold_in_sight(&mut self, id: NodeId) {
        if !self.unfolding.contains(&id) {
            self.unfolding.push(id);
        }
    }

    /// 刚排完一遍：只排露出来的那些的控件看看有没有新露出来的，排好了高变了返回真（要再排一遍）。
    pub(super) fn unfold(&mut self, shared: &mut Shared) -> bool {
        let mut unfolding = std::mem::take(&mut self.unfolding);
        unfolding.retain(|id| self.contains(*id));
        let mut unfolded = false;
        for id in unfolding.iter().copied() {
            let sight = self.sight(id);
            let mut widget = self.take_widget(id);
            let moved = widget.unfold(sight, &mut shared.text);
            self.put_widget(id, widget);
            if let Some(distance) = moved {
                self.apply(id, Change::LAYOUT | Change::PAINT);
                self.follow(id, f64::from(distance / shared.scale));
                unfolded = true;
            }
        }
        self.unfolding = unfolding;
        unfolded
    }

    /// `id` 里看着的内容往下挪了 `distance` 逻辑像素：外面最近的滚动区跟着挪。
    fn follow(&mut self, id: NodeId, distance: f64) {
        let mut child = id;
        while let Some(ancestor) = self.parent(child) {
            let mut widget = self.take_widget(ancestor);
            let change = widget.follow(distance);
            self.put_widget(ancestor, widget);
            if let Some(change) = change {
                self.apply(ancestor, change);
                return;
            }
            child = ancestor;
        }
    }

    /// `id` 露在外面的是哪一截（上沿、下沿，相对它自己的上沿）：外面一层层会裁的都裁过。刚排完、还没定范围时问的，
    /// 按各层摆的位置算。
    fn sight(&self, id: NodeId) -> Range<f32> {
        let (mut top, mut bottom) = (f32::NEG_INFINITY, f32::INFINITY);
        let (mut at, mut offset) = (id, 0.0);
        loop {
            offset += self.node(at).origin.1;
            // 浮层不按挂着它的控件摆、裁，按窗口。
            let around = self.parent(at).filter(|_| self.layer(at).is_none());
            let Some(around) = around else {
                break;
            };
            if matches!(
                self.widget(around).overflow(),
                Overflow::Clip | Overflow::Scroll
            ) {
                top = top.max(-offset);
                bottom = bottom.min(self.node(around).size.height - offset);
            }
            at = around;
        }
        top.max(-offset)..bottom.min(self.window.height as f32 - offset)
    }
}
