//! 排完版给每个节点定范围（[`Tree::update_bounds`]）时，没变的整块不走：一屏几千个控件，按一下方向键只有一两个变。

use tondo::Rect;

use super::{NodeId, Surface, Tree};

/// 节点的范围按什么算：它自己和里面的没变，这些也没变，上一遍算的就都还对。
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Standing {
    /// 左上角在面上的哪里（物理像素，小数）。
    pub(super) origin: (f32, f32),
    /// 外面裁出来的可见范围。
    pub(super) clip: Rect,
    pub(super) scale: f32,
    pub(super) surface: Surface,
    /// 装着它的正在路上，离最后的地方还差多远（[`Tree::detour`]）。
    pub(super) detour: (i32, i32),
}

impl<S: 'static> Tree<S> {
    /// `id` 变了：它和外面一层层的下一遍都要走到。没定下来的外面也都没定下来，碰到就停。
    pub(super) fn unsettle(&mut self, id: NodeId) {
        let mut current = Some(id);
        while let Some(id) = current {
            let node = self.node_mut(id);
            if node.settled.take().is_none() {
                return;
            }
            current = node.parent;
        }
    }

    /// `id` 这一整块上一遍算的都还对：里面没变，站的地方没变，它的像素也没被一起挪走。
    pub(super) fn still_stands(&self, id: NodeId, standing: Standing) -> bool {
        let node = self.node(id);
        let carried_off = || {
            self.blits
                .iter()
                .any(|blit| blit.surface == standing.surface && blit.area.intersects(node.extent))
        };
        node.settled == Some(standing) && !carried_off()
    }

    /// 里面的都定下来了，`id` 才算：浮层、滚动区这些每一遍都要重新记的没有定下来的时候，装着它们的也跟着没有。
    pub(super) fn settle(&mut self, id: NodeId, standing: Standing) {
        let children = &self.node(id).children;
        let inside = children
            .iter()
            .all(|child| self.node(*child).settled.is_some());
        self.node_mut(id).settled = inside.then_some(standing);
    }

    /// 定下来的整块都重走一遍，什么都不该变，里面也不该有每一遍都要记的（测试每一帧核对）。
    #[cfg(test)]
    pub(crate) fn check_settled(&mut self) {
        let Some(root) = self.root.filter(|_| !self.needs_layout()) else {
            return;
        };
        let place = |tree: &Self, id: NodeId| {
            let node = tree.node(id);
            let area = (node.bounds, node.clip, node.extent, node.surface);
            (
                id,
                area,
                node.painted,
                node.dirty,
                node.aloft,
                node.laid_over,
            )
        };
        let settled: Vec<NodeId> = (0..self.nodes.len())
            .map(|index| NodeId {
                index: index as u32,
                generation: self.generations[index],
            })
            .filter(|id| self.contains(*id) && self.node(*id).settled.is_some())
            .collect();
        let before: Vec<_> = settled.iter().map(|id| place(self, *id)).collect();
        for node in self.nodes.iter_mut().flatten() {
            node.settled = None;
        }
        let (was_aloft, drawn) = self.morphs.forget_for_check();
        let walked = self.walked;
        self.place_everything(root, self.window_scale);
        self.walked = walked;
        self.morphs.was_aloft = was_aloft;
        for (id, before) in settled.iter().zip(before) {
            let what = self.widget(*id).kind();
            assert_eq!(
                place(self, *id),
                before,
                "{what} 变了没有说，跳过它就摆错了"
            );
        }
        let recorded = (self.readers.iter().copied())
            .chain(self.scrolls.iter().copied())
            .chain(self.slid_out.iter().map(|(id, _)| *id))
            .chain(self.floating.iter().filter_map(|float| self.parent(*float)));
        for id in recorded {
            let what = self.widget(id).kind();
            assert!(!settled.contains(&id), "{what} 每一遍都要重新记，不能跳过");
        }
        if let Some(drawn) = drawn {
            assert_eq!(self.morphs.drawn_areas(), drawn, "飞的东西记的地方不对");
        }
    }
}
