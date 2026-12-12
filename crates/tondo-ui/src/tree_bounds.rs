//! 排完以后：每个节点在窗口里的范围、浮层摆在哪、滚动能不能直接挪像素、这一帧要重画哪里。

use tondo::{Damage, Rect};

use super::{NodeId, Tree};
use crate::units::{Constraints, Extent};
use crate::widget::{Layer, Overflow, Shared};

/// 一块整体平移的像素：先挪，再画要重画的。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Blit {
    pub area: Rect,
    /// 往下挪多少（物理像素，负数往上）。
    pub dy: i32,
}

impl Blit {
    /// 挪完以后没有像素挪进来的那一条。
    fn exposed(&self) -> Rect {
        let area = self.area;
        if self.dy > 0 {
            Rect::new(area.x, area.y, area.width, self.dy)
        } else {
            Rect::new(area.x, area.bottom() + self.dy, area.width, -self.dy)
        }
    }
}

/// 这一帧画布上要做的：先挪这几块像素，再重画这些区域。
pub struct Repaint {
    pub blits: Vec<Blit>,
    pub regions: Damage,
}

impl<S: 'static> Tree<S> {
    /// 从根排一遍（没变的子树用缓存），再算出每个节点在窗口里的范围；范围变了的要重画。
    pub fn layout_root(&mut self, constraints: Constraints, shared: &mut Shared, app: &S) {
        let Some(root) = self.root else {
            return;
        };
        self.window = Rect::new(
            0,
            0,
            constraints.max.width.round() as i32,
            constraints.max.height.round() as i32,
        );
        self.layout_node(root, constraints, shared, app);
        self.place(root, 0.0, 0.0);
        self.floating.clear();
        self.readers.clear();
        self.update_bounds(root, (0.0, 0.0), self.window, 0, shared.scale);
        // 浮层最后摆：它们挂着的控件已经摆好了，又画在所有东西上面（挪像素的规矩按画的顺序）。
        let mut next = 0;
        while next < self.floating.len() {
            let float = self.floating[next];
            next += 1;
            let origin = self.float_origin(float, shared.scale);
            self.update_bounds(float, origin, self.window, 0, shared.scale);
        }
    }

    /// 浮层摆在哪（物理像素）：贴着父控件，或者在窗口底部；不出窗口。
    fn float_origin(&self, id: NodeId, scale: f32) -> (f32, f32) {
        let size = self.node(id).size;
        let anchor = self
            .parent(id)
            .map_or(self.window, |parent| self.bounds(parent));
        let window = self.window;
        let layer = self.layer(id).expect("只摆浮层");
        let gap = scale
            * match layer {
                Layer::Menu => 6.0,
                Layer::Tip => 8.0,
                Layer::Notice => 24.0,
            };
        let (x, y) = match layer {
            Layer::Menu | Layer::Tip => {
                let x = match layer {
                    Layer::Menu => anchor.x as f32,
                    _ => anchor.x as f32 + (anchor.width as f32 - size.width) / 2.0,
                };
                let below = anchor.bottom() as f32 + gap;
                let above = anchor.y as f32 - gap - size.height;
                let fits_below = below + size.height <= window.bottom() as f32;
                (
                    x,
                    if fits_below || above < window.y as f32 {
                        below
                    } else {
                        above
                    },
                )
            }
            Layer::Notice => (
                window.x as f32 + (window.width as f32 - size.width) / 2.0,
                window.bottom() as f32 - gap - size.height,
            ),
        };
        let right = (window.right() as f32 - size.width).max(window.x as f32);
        (x.clamp(window.x as f32, right), y)
    }

    /// 定下节点在窗口里的范围和可见范围。`shift` 是它所在的那块像素这一帧挪了多少（0 是没挪）：
    /// 跟着挪了的节点不用重画，没跟着挪的（滚动条、换了位置的）像素被挪走了，要重画。
    fn update_bounds(
        &mut self,
        id: NodeId,
        origin: (f32, f32),
        clip: Rect,
        shift: i32,
        scale: f32,
    ) {
        let node = self.node(id);
        let bounds = snap(origin, node.size);
        let moved_along = shift != 0
            && !node.dirty
            && node.painted.is_some()
            && bounds == node.bounds.translate(0, shift);
        let changed = bounds != node.bounds || clip != node.clip;
        let node = self.node_mut(id);
        node.bounds = bounds;
        node.clip = clip;
        if moved_along {
            // 原来露着的部分跟着像素挪到了新位置，新露出来的部分在露出的那一条里重画。
            let area = self.paint_area(id, scale);
            self.node_mut(id).painted = Some(area);
        } else if shift != 0 || changed || self.under_blit(id) {
            self.mark_dirty(id);
        }
        if self.widget(id).backdrop(bounds, scale).is_some() {
            self.readers.push(id);
        }
        let overflow = self.widget(id).overflow();
        let inner_clip = match overflow {
            Overflow::Visible => clip,
            Overflow::Clip | Overflow::Scroll => clip.intersect(bounds),
        };
        let inner_shift = if shift != 0 {
            shift
        } else if overflow == Overflow::Scroll && !self.node(id).dirty {
            self.plan_blit(id, origin, inner_clip)
        } else {
            0
        };
        let mut extent = self.paint_area(id, scale);
        for index in 0..self.node(id).children.len() {
            let child = self.node(id).children[index];
            if self.layer(child).is_some() {
                self.floating.push(child);
                continue;
            }
            let offset = self.node(child).origin;
            self.update_bounds(
                child,
                (origin.0 + offset.0, origin.1 + offset.1),
                inner_clip,
                inner_shift,
                scale,
            );
            extent = extent.union(self.node(child).extent);
        }
        self.node_mut(id).extent = extent;
    }

    /// 滚动区里的子控件一起上下挪了多少：按画过、挪了位置的子控件里最多的那个挪法算，能挪像素
    /// 就记下。没按这个量挪的子控件（滑过去的选中块、滚动条）在 [`Self::update_bounds`] 里被标记
    /// 重画，所以挑哪个都对，挑最多的那个重画得最少。
    fn plan_blit(&mut self, id: NodeId, origin: (f32, f32), area: Rect) -> i32 {
        let mut moves: Vec<i32> = self
            .node(id)
            .children
            .iter()
            .filter_map(|child| {
                let child = self.node(*child);
                child.painted?;
                let bounds = snap(
                    (origin.0 + child.origin.0, origin.1 + child.origin.1),
                    child.size,
                );
                let dy = bounds.y - child.bounds.y;
                (dy != 0 && bounds == child.bounds.translate(0, dy)).then_some(dy)
            })
            .collect();
        moves.sort_unstable();
        let most = moves
            .chunk_by(|a, b| a == b)
            .max_by_key(|run| run.len())
            .map(|run| run[0]);
        match most {
            Some(dy) if dy.abs() < area.height => {
                self.blits.push(Blit { area, dy });
                dy
            }
            _ => 0,
        }
    }

    /// 画在挪了的像素上面的节点（按画的顺序在滚动区后面）：它的像素被一起挪走了。
    fn under_blit(&self, id: NodeId) -> bool {
        self.node(id)
            .painted
            .is_some_and(|painted| self.blits.iter().any(|blit| blit.area.intersects(painted)))
    }

    /// 这一帧画布上要做的：先挪像素，再重画变了的节点上次和这次画的范围、删掉的节点画过的
    /// 范围、挪完露出来的那一条。记下这次画的范围，下一次比较用。
    pub fn take_damage(&mut self, scale: f32) -> Repaint {
        let blits = std::mem::take(&mut self.blits);
        let mut regions = Damage::default();
        // 挪像素以前画上去的：原地要重画，被挪到滚动区里别处的那一份也要。
        let stale = |regions: &mut Damage, rect: Rect| {
            regions.add(rect);
            for blit in &blits {
                regions.add(
                    rect.intersect(blit.area)
                        .translate(0, blit.dy)
                        .intersect(blit.area),
                );
            }
        };
        for rect in std::mem::take(&mut self.removed) {
            stale(&mut regions, rect);
        }
        for id in std::mem::take(&mut self.dirty) {
            if !self.contains(id) {
                continue;
            }
            let area = self.paint_area(id, scale);
            let node = self.node_mut(id);
            node.dirty = false;
            if let Some(previous) = node.painted.replace(area) {
                stale(&mut regions, previous);
            }
            regions.add(area);
        }
        for blit in &blits {
            regions.add(blit.exposed());
        }
        for id in self.readers.iter().filter(|id| self.contains(**id)) {
            let node = self.node(*id);
            if let Some((trigger, region)) = self.widget(*id).backdrop(node.bounds, scale) {
                regions.absorb(trigger, region.intersect(node.clip));
            }
        }
        Repaint { blits, regions }
    }

    /// 整窗重画：所有节点都按这次的范围记下。
    pub fn mark_all_painted(&mut self, scale: f32) {
        self.dirty.clear();
        self.removed.clear();
        self.blits.clear();
        for index in 0..self.nodes.len() {
            if self.nodes[index].is_some() {
                let id = NodeId {
                    index: index as u32,
                    generation: self.generations[index],
                };
                let area = self.paint_area(id, scale);
                let node = self.node_mut(id);
                node.painted = Some(area);
                node.dirty = false;
            }
        }
    }

    pub(super) fn paint_area(&self, id: NodeId, scale: f32) -> Rect {
        let node = self.node(id);
        let reach = (self.widget(id).reach() * scale).ceil() as i32;
        node.bounds.inset(-reach).intersect(node.clip)
    }
}

/// 排好的位置和尺寸对齐到整像素。用 `floor(v + 0.5)` 不用 `round`：前者整体平移整数个像素
/// 结果也正好平移这么多（跨过零也是），滚动挪像素靠这一点认出「跟着挪了」的节点。
fn snap(origin: (f32, f32), size: Extent) -> Rect {
    let pixel = |value: f32| (value + 0.5).floor() as i32;
    Rect::from_edges(
        pixel(origin.0),
        pixel(origin.1),
        pixel(origin.0 + size.width),
        pixel(origin.1 + size.height),
    )
}
