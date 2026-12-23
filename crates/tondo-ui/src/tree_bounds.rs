//! 排完以后：每个节点在哪个面上、在面上的范围，浮层、弹出面摆在哪，滚动能不能直接挪像素，
//! 每个面这一帧要重画哪里。

use std::collections::{HashMap, HashSet};

use tondo::{Damage, Rect};

use super::{NodeId, PopupPlacement, Surface, Tree};
use crate::element::Key;
use crate::units::{Constraints, Extent};
use crate::widget::{Anchor, Layer, Morphing, Overflow, Shared, Sizing};

/// 一块整体平移的像素：先挪，再画要重画的。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Blit {
    pub surface: Surface,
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

/// [`crate::morph`] 每次排版画在哪（窗口里的物理像素），按标签记：只留上一次和这一次的，上一次没画的
/// （滚出去了、早删了）新出现时就地淡入，不从很久以前的地方飞过来。
#[derive(Default)]
pub(super) struct Morphs {
    before: HashMap<Key, Rect>,
    now: HashMap<Key, Rect>,
    /// 这次排版里起飞了的。
    flown: HashSet<Key>,
    /// 正在定范围的这一块盖在换走的内容上面（[`Tree::lay_over`]）：是哪个节点、露出来的范围。
    stage: Option<(NodeId, Rect)>,
    /// 飞着的。
    aloft: Vec<Aloft>,
    /// 正在排换了样子的子控件（[`crate::widget::LayoutCx::restyling`]）：只有这时排的才飞。
    restyling: bool,
}

struct Aloft {
    id: NodeId,
    /// 在哪一块上（[`Tree::lay_over`]）。
    stage: NodeId,
    sizing: Sizing,
}

/// 这一帧画布上要做的：先挪这几块像素，再重画这些区域。
pub struct Repaint {
    pub blits: Vec<Blit>,
    pub regions: Damage,
}

impl<S: 'static> Tree<S> {
    /// `id` 里 `area` 这一块（物理像素，窗口坐标）要露出来（键盘把焦点挪到了它上面、光标挪到了外面）：由近到远交给
    /// 祖先，滚的控件滚到看得见。
    pub(crate) fn reveal(&mut self, id: NodeId, area: Rect) {
        let mut child = id;
        while let Some(ancestor) = self.parent(child) {
            // 钉住不滚的（顶栏、表头、滚动条）一直看得见：它所在的滚动区不为它滚。
            if !self.widget(child).pinned() {
                let bounds = self.bounds(ancestor);
                let mut widget = self.take_widget(ancestor);
                let change = widget.reveal(area, bounds);
                self.put_widget(ancestor, widget);
                self.apply(ancestor, change);
            }
            child = ancestor;
        }
    }

    /// `id` 外面最近的滚动区滚 `distance` 逻辑像素（[`crate::EventCx::scroll_by`]）。
    pub(crate) fn scroll_by(&mut self, id: NodeId, distance: f64) {
        let mut child = id;
        while let Some(ancestor) = self.parent(child) {
            let mut widget = self.take_widget(ancestor);
            let change = widget.scroll_by(distance);
            self.put_widget(ancestor, widget);
            if let Some(change) = change {
                self.apply(ancestor, change);
                self.start_animating(ancestor);
                return;
            }
            child = ancestor;
        }
    }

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
        self.window_scale = shared.scale;
        let morphs = &mut self.morphs;
        std::mem::swap(&mut morphs.before, &mut morphs.now);
        morphs.now.clear();
        morphs.flown.clear();
        self.layout_node(root, constraints, shared, app);
        self.place(root, 0.0, 0.0);
        self.floating.clear();
        let previous = std::mem::take(&mut self.popups);
        self.readers.clear();
        self.scrolls.clear();
        self.morphs.aloft.clear();
        self.update_bounds(
            root,
            (0.0, 0.0),
            self.window,
            0,
            shared.scale,
            Surface::Window,
        );
        // 浮层最后摆：它们挂着的控件已经摆好了，又画在所有东西上面（挪像素的规矩按画的顺序）。
        // 子菜单在摆它的菜单时才加进来，所以总在它的菜单后面。
        let mut next = 0;
        while next < self.floating.len() {
            let float = self.floating[next];
            next += 1;
            match self.layer(float) {
                Some(Layer::Menu(anchor)) => {
                    let placement = self.place_popup(float, anchor);
                    let origin = (placement.body.x as f32, placement.body.y as f32);
                    let (width, height) =
                        (placement.size.width as i32, placement.size.height as i32);
                    let surface = Surface::Popup(float);
                    self.popups.push(placement);
                    self.update_bounds(
                        float,
                        origin,
                        Rect::new(0, 0, width, height),
                        0,
                        placement.scale,
                        surface,
                    );
                }
                _ => {
                    let origin = self.float_origin(float, shared.scale);
                    self.update_bounds(
                        float,
                        origin,
                        self.window,
                        0,
                        shared.scale,
                        Surface::Window,
                    );
                }
            }
        }
        self.keep_closing_popups(previous);
        self.resume_in_sight();
    }

    /// 弹出面：锚点在挂着它的控件所在的面上（按那个面的缩放）；面四周留出影子的一圈，整块按
    /// 整数个逻辑像素取（按自己的缩放），缓冲区和合成器摆的大小严丝合缝，不发虚。
    fn place_popup(&self, float: NodeId, anchor: Anchor) -> PopupPlacement {
        let owner = self.parent(float).expect("菜单挂在控件上");
        let owner_bounds = self.bounds(owner);
        let owner_scale = self.surface_scale(self.surface(owner));
        let scale = self.node(float).popup_scale.unwrap_or(owner_scale);
        let anchor_rect = match anchor.area {
            None => owner_bounds,
            Some((x, y, width, height)) => {
                let px = |logical: f32| (logical * owner_scale).round() as i32;
                Rect::new(
                    owner_bounds.x + px(x),
                    owner_bounds.y + px(y),
                    px(width).max(1),
                    px(height).max(1),
                )
            }
        };
        let margin = (self.widget(float).reach() * scale).ceil() as i32;
        let size = self.node(float).size;
        let body_size = (size.width.round() as i32, size.height.round() as i32);
        let whole = |body: i32| {
            let logical = ((body + 2 * margin) as f32 / scale).ceil();
            (logical * scale).round() as u32
        };
        PopupPlacement {
            float,
            parent: self.surface(owner),
            anchor: anchor_rect,
            side: anchor.side,
            size: tondo::Size {
                width: whole(body_size.0),
                height: whole(body_size.1),
            },
            body: Rect::new(margin, margin, body_size.0, body_size.1),
            scale,
        }
    }

    /// 窗口上的浮层摆在哪（物理像素）：提示贴着父控件居中，滑块上的一块在指针正上方，补全贴着父控件靠左，通知在窗口底部；不出窗口。
    fn float_origin(&self, id: NodeId, scale: f32) -> (f32, f32) {
        let size = self.node(id).size;
        let anchor = self
            .parent(id)
            .map_or(self.window, |parent| self.bounds(parent));
        let window = self.window;
        let (x, y) = match self.layer(id).expect("只摆浮层") {
            Layer::Dialog { .. } => (window.x as f32, window.y as f32),
            Layer::Notice => (
                window.x as f32 + (window.width as f32 - size.width) / 2.0,
                window.bottom() as f32 - 24.0 * scale - size.height,
            ),
            Layer::Above { center } => (
                anchor.x as f32 + center * scale - size.width / 2.0,
                (anchor.y as f32 - 8.0 * scale - size.height).max(window.y as f32),
            ),
            layer @ (Layer::Menu(_) | Layer::Tip | Layer::Dropdown) => {
                let (gap, x) = match layer {
                    Layer::Dropdown => (4.0 * scale, anchor.x as f32),
                    _ => (
                        8.0 * scale,
                        anchor.x as f32 + (anchor.width as f32 - size.width) / 2.0,
                    ),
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
        surface: Surface,
    ) {
        let node = self.node(id);
        let origin = node.left_at.unwrap_or(origin);
        let bounds = snap(origin, node.size);
        let clip = match node.cut {
            0 => clip,
            cut => clip.intersect(Rect::from_edges(
                clip.x,
                bounds.y + cut,
                clip.right(),
                clip.bottom().max(bounds.y + cut),
            )),
        };
        let morph = self.widget(id).morph(bounds);
        let (dx, dy) = morph.map_or((0, 0), |morph| morph.shift);
        let flying = morph.filter(|_| (dx, dy) != (0, 0) && !node.frozen);
        let stage_around = self.morphs.stage;
        let (aloft, clip) = match (flying, stage_around) {
            // 从隔壁一栏飞过来的，路上不在自己那一栏里。上下照旧：顶上是列头的边。
            (Some(Morphing { sizing, .. }), Some((stage, area))) => {
                self.morphs.aloft.push(Aloft { id, stage, sizing });
                let across = Rect::from_edges(area.x, clip.y, area.right(), clip.bottom());
                (true, across)
            }
            (Some(_), None) | (None, _) => (false, clip),
        };
        let node = self.node(id);
        let moved_along = shift != 0
            && !node.dirty
            && node.painted.is_some()
            && bounds == node.bounds.translate(0, shift);
        let changed = bounds != node.bounds || clip != node.clip || surface != node.surface;
        let node = self.node_mut(id);
        node.bounds = bounds;
        node.clip = clip;
        node.surface = surface;
        node.aloft = aloft;
        if node.laid_over {
            self.morphs.stage = Some((id, clip));
        }
        if moved_along {
            // 原来露着的部分跟着像素挪到了新位置，新露出来的部分在露出的那一条里重画。
            let area = self.paint_area(id, scale);
            self.node_mut(id).painted = Some(area);
        } else if (changed || self.under_blit(id)) && self.widget(id).paints() {
            // 没跟着挪、范围也没变的，只有像素被挪走了才要重画：钉住不滚的表头不在挪的那块里。
            self.mark_dirty(id);
        } else if changed {
            // 自己不画的（只摆子控件）：挪了、变了大小也不用整块重画，挪了的子控件自己会重画。记下现在的范围，
            // 之后拿掉它时按这个范围补画底下。
            let area = self.paint_area(id, scale);
            self.node_mut(id).painted = Some(area);
        }
        if self.widget(id).backdrop(bounds, scale).is_some() {
            self.readers.push(id);
        }
        let overflow = self.widget(id).overflow();
        if overflow == Overflow::Scroll {
            self.scrolls.push(id);
        }
        let inner_clip = match overflow {
            Overflow::Visible => clip,
            Overflow::Clip | Overflow::Scroll => clip.intersect(bounds),
        };
        let scrolling_clip = match overflow {
            Overflow::Scroll => inner_clip.intersect(self.widget(id).scroll_area(bounds)),
            Overflow::Visible | Overflow::Clip => inner_clip,
        };
        let pattern = self.widget(id).pattern_origin();
        let pattern_before = std::mem::replace(&mut self.node_mut(id).pattern, pattern);
        let inner_shift = if shift != 0 {
            shift
        } else if overflow == Overflow::Scroll && !self.node(id).dirty && !self.is_laid_over(id) {
            let along = |dy: i32| match (pattern_before, pattern) {
                (Some(before), Some(now)) => now == (before.0, before.1 + dy),
                (None, None) => true,
                (None, Some(_)) | (Some(_), None) => false,
            };
            self.plan_blit(id, origin, scrolling_clip, surface, along)
        } else {
            0
        };
        // 花样挪了，像素没跟着挪：整块重画。
        if pattern != pattern_before && inner_shift == 0 {
            self.mark_dirty(id);
        }
        let mut extent = self.paint_area(id, scale);
        for index in 0..self.node(id).children.len() {
            let child = self.node(id).children[index];
            if self.layer(child).is_some() {
                self.floating.push(child);
                continue;
            }
            let offset = self.node(child).origin;
            let offset = (offset.0 + dx as f32, offset.1 + dy as f32);
            let clip = match self.widget(child).pinned() {
                true => inner_clip,
                false => scrolling_clip,
            };
            self.update_bounds(
                child,
                (origin.0 + offset.0, origin.1 + offset.1),
                clip,
                inner_shift,
                scale,
                surface,
            );
            extent = extent.union(self.node(child).extent);
        }
        self.node_mut(id).extent = extent;
        self.morphs.stage = stage_around;
        // 换走的那一份停在原处，飞的是新的那一份。
        let morph = morph.filter(|_| !self.node(id).frozen);
        if let (Some(morph), Some(content)) = (morph, self.node(id).children.first()) {
            let drawn = self.node(*content).bounds;
            self.morphs.now.insert(morph.tag, drawn);
        }
    }

    /// `stage` 这一块上飞着的，按画的顺序：各走各的会叠在一起，字画在图标上面，不被别的图标遮住。
    pub(super) fn aloft_on(&self, stage: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        [Sizing::Grows, Sizing::Kept]
            .into_iter()
            .flat_map(move |sizing| {
                let aloft = self.morphs.aloft.iter();
                aloft.filter(move |flight| (flight.stage, flight.sizing) == (stage, sizing))
            })
            .map(|flight| flight.id)
    }

    /// 标签是 `tag` 的 [`crate::morph`] 上一次排版画在哪：它从那里飞过来。
    pub(crate) fn morphed_from(&mut self, tag: Key) -> Option<Rect> {
        let from = self.morphs.before.get(&tag).copied()?;
        self.morphs.flown.insert(tag);
        Some(from)
    }

    pub(crate) fn is_restyling(&self) -> bool {
        self.morphs.restyling
    }

    pub(crate) fn set_restyling(&mut self, restyling: bool) {
        self.morphs.restyling = restyling;
    }

    /// 换走的内容（[`Self::freeze`]）里，这次排版飞到新内容里去了的不再画：同一个东西只有一份。
    pub(crate) fn hide_flown(&mut self, id: NodeId) {
        let mut pending = vec![id];
        while let Some(next) = pending.pop() {
            let morph = self.widget(next).morph(self.bounds(next));
            match morph.is_some_and(|morph| self.morphs.flown.contains(&morph.tag)) {
                true => self.fade(next, 0.0),
                false => pending.extend_from_slice(&self.node(next).children),
            }
        }
    }

    /// 滚动区里的子控件一起上下挪了多少：按画过的子控件里画出来的像素最多的那个挪法算，能挪像素就记下。
    /// 没按这个量挪的子控件（滑过去的选中块、滚动条、没动的）在 [`Self::update_bounds`] 里被标记重画，所以
    /// 挑哪个都对，挑最多的那个重画得最少。
    ///
    /// 画出来的像素过半这么挪才挪（滚动、展开时下面那一串）：换排序、列表↔网格时条目各走各的，展开靠底下
    /// 那一项时大半没动，挪一整块像素省不下什么，别的反而都要重画（8K 下列表那块挪一次 5 毫秒多）。
    /// `along` 说底上的花样是不是也这么挪。
    fn plan_blit(
        &mut self,
        id: NodeId,
        origin: (f32, f32),
        area: Rect,
        surface: Surface,
        along: impl Fn(i32) -> bool,
    ) -> i32 {
        let mut seen_total = 0;
        let mut moves: Vec<(i32, i64)> = Vec::new();
        for child in &self.node(id).children {
            let child = self.node(*child);
            let Some(painted) = child.painted else {
                continue;
            };
            let bounds = snap(
                (origin.0 + child.origin.0, origin.1 + child.origin.1),
                child.size,
            );
            let seen = painted.intersect(area).area();
            seen_total += seen;
            let dy = bounds.y - child.bounds.y;
            if dy != 0 && bounds == child.bounds.translate(0, dy) {
                moves.push((dy, seen));
            }
        }
        moves.sort_unstable();
        let most = moves
            .chunk_by(|a, b| a.0 == b.0)
            .map(|run| (run[0].0, run.iter().map(|(_, seen)| seen).sum::<i64>()))
            .max_by_key(|(_, together)| *together);
        match most {
            Some((dy, together))
                if dy.abs() < area.height && 2 * together > seen_total && along(dy) =>
            {
                self.blits.push(Blit { surface, area, dy });
                dy
            }
            _ => 0,
        }
    }

    /// 画在挪了的像素上面的节点（按画的顺序在滚动区后面）：它的像素被一起挪走了。
    fn under_blit(&self, id: NodeId) -> bool {
        let node = self.node(id);
        node.painted.is_some_and(|painted| {
            self.blits
                .iter()
                .any(|blit| blit.surface == node.surface && blit.area.intersects(painted))
        })
    }

    /// `surface` 面这一帧要做的：先挪像素，再重画变了的节点上次和这次画的范围、删掉的节点画过的
    /// 范围、挪完露出来的那一条。记下这次画的范围，下一次比较用。别的面的留着等它们画。
    pub fn take_damage(&mut self, surface: Surface) -> Repaint {
        let scale = self.surface_scale(surface);
        self.forget_gone_surfaces();
        let (blits, others): (Vec<Blit>, Vec<Blit>) = std::mem::take(&mut self.blits)
            .into_iter()
            .partition(|blit| blit.surface == surface);
        self.blits = others;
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
        let (removed, others): (Vec<_>, Vec<_>) = std::mem::take(&mut self.removed)
            .into_iter()
            .partition(|(on, _)| *on == surface);
        self.removed = others;
        for (_, rect) in removed {
            stale(&mut regions, rect);
        }
        let (dirty, others): (Vec<NodeId>, Vec<NodeId>) = std::mem::take(&mut self.dirty)
            .into_iter()
            .partition(|id| self.surface(*id) == surface);
        self.dirty = others;
        for id in dirty {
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
        let backdrops: Vec<(Rect, Rect)> = self
            .readers
            .iter()
            .filter(|id| self.contains(**id) && self.surface(**id) == surface)
            .filter_map(|id| {
                let node = self.node(*id);
                let (glass, region) = self.widget(*id).backdrop(node.bounds, scale)?;
                Some((glass, region.intersect(node.clip)))
            })
            .collect();
        regions.absorb(&backdrops);
        Repaint { blits, regions }
    }

    /// 删掉的节点、收起的弹出面上还记着的要重画的丢掉：它们的面已经没了，不会再来取。
    fn forget_gone_surfaces(&mut self) {
        let alive = |tree: &Self, surface: Surface| match surface {
            Surface::Window => true,
            Surface::Popup(float) => tree
                .popups
                .iter()
                .any(|popup| popup.float == float && tree.stored(float)),
        };
        let dirty = std::mem::take(&mut self.dirty);
        self.dirty = dirty
            .into_iter()
            .filter(|id| self.stored(*id) && alive(self, self.surface(*id)))
            .collect();
        let removed = std::mem::take(&mut self.removed);
        self.removed = removed
            .into_iter()
            .filter(|(surface, _)| alive(self, *surface))
            .collect();
        let blits = std::mem::take(&mut self.blits);
        self.blits = blits
            .into_iter()
            .filter(|blit| alive(self, blit.surface))
            .collect();
    }

    /// `surface` 整面重画：上面的节点都按这次的范围记下，要重画的都清掉。
    pub fn mark_painted(&mut self, surface: Surface) {
        let scale = self.surface_scale(surface);
        self.forget_gone_surfaces();
        self.removed.retain(|(on, _)| *on != surface);
        self.blits.retain(|blit| blit.surface != surface);
        let dirty = std::mem::take(&mut self.dirty);
        self.dirty = dirty
            .into_iter()
            .filter(|id| self.surface(*id) != surface)
            .collect();
        for index in 0..self.nodes.len() {
            let Some(node) = &self.nodes[index] else {
                continue;
            };
            if node.surface != surface {
                continue;
            }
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
