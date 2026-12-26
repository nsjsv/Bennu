//! 按区域重画：从哪个节点画起、画哪些节点。窗口和每块弹出面各画各的。

use tondo::{Canvas, Color, DragImage, FontWeight, Painter, Rect};

use super::{NodeId, Surface, Tree, Vacated};
use crate::widget::{Overflow, PaintCx, Shared, Underglow};

/// 拖着走的图最宽多少（逻辑像素）：一整行太宽，只取左边一段（图标和名字在那里）。
const DRAG_WIDTH: f32 = 320.0;
const DRAG_SHADOW_SIGMA: f32 = 10.0;
const DRAG_SHADOW_OFFSET: f32 = 4.0;
/// 拖好几个时卡片右上角标个数的那个小圆块：高、字两边留多少（逻辑像素）。字是说明那一档。
const COUNT_HEIGHT: f32 = 20.0;
const COUNT_PADDING: f32 = 6.0;

impl<S: 'static> Tree<S> {
    /// 重画画笔裁剪范围这一块。滚动区画自己时把整个范围清掉，压在它底下的窗口底、卡片白画：
    /// 这块碰到滚动区的部分从滚动区画起（再画按顺序盖在它上面的），其余部分照常从根画起。
    pub fn paint(&self, painter: &mut Painter, shared: &mut Shared) {
        let region = painter.clip();
        let backdrops = self.backdrops(region, shared);
        self.paint_split(region, &backdrops, painter, shared);
    }

    /// 在 `region` 里画的读底下像素的控件（毛玻璃）各要读哪块：要在同一次里先画好（[`crate::Widget::backdrop`]）。用上次
    /// 糊好的那块不读。
    fn backdrops(&self, region: Rect, shared: &Shared) -> Vec<Rect> {
        self.glasses(Surface::Window, shared.scale)
            .filter(|glass| Some(glass.id) != shared.kept_glass && glass.pane.intersects(region))
            .map(|glass| glass.read)
            .collect()
    }

    fn paint_split(
        &self,
        region: Rect,
        backdrops: &[Rect],
        painter: &mut Painter,
        shared: &mut Shared,
    ) {
        // 分开画的每一块里，玻璃要读的要么整块都在、要么一点不碰：切开了先画的那块会读到后画的那块的旧像素。
        let whole = |piece: Rect| {
            backdrops
                .iter()
                .all(|read| !read.intersects(piece) || piece.contains_rect(*read))
        };
        let covered = self
            .scrolls
            .iter()
            .filter(|id| self.contains(**id) && self.surface(**id) == Surface::Window)
            // 从滚动区画起就不画它底下的祖先了：它或祖先淡着的话底下会透出来，不能这样省。
            .filter(|id| {
                self.path_to(**id)
                    .iter()
                    .all(|node| self.node(*node).opacity >= 1.0)
            })
            .map(|id| {
                (
                    *id,
                    self.node(*id)
                        .bounds
                        .intersect(self.node(*id).clip)
                        .intersect(self.own_ground(*id))
                        .intersect(region),
                )
            })
            .filter(|(_, part)| !part.is_empty() && whole(*part) && region.minus(*part).all(whole))
            .max_by_key(|(_, part)| part.area());
        let Some((scroll, part)) = covered else {
            return self.paint_everything(&mut painter.clipped(region), shared);
        };
        {
            let mut inside = painter.clipped(part);
            self.paint_from(scroll, &mut inside, shared);
            self.paint_floats(&mut inside, shared);
        }
        for rest in region.minus(part) {
            self.paint_split(rest, backdrops, painter, shared);
        }
    }

    /// 不挑起点，清成窗口底色以后从根画起：测试拿它当标准答案，核对省掉的那些是不是真能省。
    pub fn paint_everything(&self, painter: &mut Painter, shared: &mut Shared) {
        let clip = painter.clip();
        painter.clear(clip, shared.grounds.window);
        // 窗口底也是一层底：悬停底飞过没有自己底色的地方（侧栏）时画在这上面。
        if let Underglow::Window(Some(look)) = shared.underglow {
            look.paint(painter, self.window, &shared.theme, 1.0);
        }
        if let Some(root) = self.root {
            shared.on_ground(shared.grounds.window, |shared| {
                self.paint_node(root, painter, shared)
            });
        }
        self.paint_floats(painter, shared);
    }

    /// 窗口上的浮层（提示、通知）：菜单在自己的面上画。浮在悬停底上面，里面的控件自己画悬停底。挂着它的正在淡掉时跟着
    /// 一起淡。
    fn paint_floats(&self, painter: &mut Painter, shared: &mut Shared) {
        shared.without_glow(|shared| {
            for float in &self.floating {
                if self.contains(*float) && self.surface(*float) == Surface::Window {
                    self.paint_faded(*float, self.opacity_within(*float, None), painter, shared);
                }
            }
        });
    }

    /// 画弹出面 `float` 上画笔裁剪范围这一块：清成透明（影子那一圈透出底下），再按它自己的缩放画
    /// 菜单。
    pub fn paint_popup(&self, float: NodeId, painter: &mut Painter, shared: &mut Shared) {
        let clip = painter.clip();
        painter.clear(clip, Color::TRANSPARENT);
        if self.stored(float) {
            let window_scale = shared.scale;
            shared.scale = self.surface_scale(Surface::Popup(float));
            shared.see_through(|shared| {
                shared.without_glow(|shared| self.paint_node(float, painter, shared));
            });
            shared.scale = window_scale;
        }
    }

    /// 拖出去时跟着指针走的图：节点照它此刻在窗口上的样子，放在一张浮起来的卡片上（圆角、影子）。
    /// `pointer` 是拖起来的地方（窗口坐标），图上对着指针的也是那一点。
    pub fn drag_image(
        &self,
        id: NodeId,
        pointer: (f64, f64),
        count: usize,
        shared: &mut Shared,
    ) -> Option<DragImage> {
        let node = self.node(id);
        let visible = node.bounds.intersect(node.clip);
        let scale = shared.scale;
        let width = visible.width.min((DRAG_WIDTH * scale).round() as i32);
        let card = Rect::new(visible.x, visible.y, width, visible.height);
        if card.is_empty() {
            return None;
        }
        // 节点按窗口坐标画：画在一张窗口大的画布上（只有卡片那几行真用到内存），再裁下来。
        let mut scratch = Canvas::new(self.window.width as u32, self.window.height as u32);
        shared.see_through(|shared| {
            shared.without_glow(|shared| self.paint_node(id, &mut scratch.painter(card), shared));
        });
        let content = scratch.image(card);
        let margin = ((3.0 * DRAG_SHADOW_SIGMA + DRAG_SHADOW_OFFSET) * scale).ceil() as i32;
        let mut canvas = Canvas::new(
            (card.width + 2 * margin) as u32,
            (card.height + 2 * margin) as u32,
        );
        let placed = Rect::new(margin, margin, card.width, card.height);
        let palette = &shared.theme.palette;
        let radius = shared.theme.radius.control * scale;
        {
            let mut painter = canvas.painter(canvas.bounds());
            painter.draw_shadow(
                placed,
                (DRAG_SHADOW_OFFSET * scale).round() as i32,
                radius,
                DRAG_SHADOW_SIGMA * scale,
                palette.shadow,
            );
            painter.fill_rounded_rect(placed, radius, palette.popover);
            painter.draw_image(&content, (margin, margin), placed, radius);
            if count > 1 {
                // 卡片只画了按住的那一个：拖的是好几个，右上角标出来，落在四周留给影子的那圈里。
                let line = shared.text.line(
                    &count.to_string(),
                    shared.theme.text.caption * scale * shared.text_scale,
                    FontWeight::Medium,
                );
                let height = (COUNT_HEIGHT * scale).round() as i32;
                let width = (line.width() + 2.0 * COUNT_PADDING * scale)
                    .round()
                    .max(height as f32) as i32;
                let badge = Rect::new(
                    placed.right() - width / 2,
                    placed.y - height / 2,
                    width,
                    height,
                );
                painter.fill_rounded_rect(badge, height as f32 / 2.0, palette.accent);
                line.draw(
                    &mut painter,
                    &mut shared.text,
                    badge.x + ((width as f32 - line.width()) / 2.0).round() as i32,
                    badge.y + ((height as f32 - line.height()) / 2.0).round() as i32,
                    palette.on_accent,
                );
            }
        }
        let grip = (
            margin + ((pointer.0 - f64::from(card.x)) as i32).clamp(0, card.width),
            margin + ((pointer.1 - f64::from(card.y)) as i32).clamp(0, card.height),
        );
        Some(DragImage { canvas, grip })
    }

    /// 窗口多大（物理像素）。
    pub(crate) fn window_rect(&self) -> Rect {
        self.window
    }

    /// 节点露出来的那块（祖先裁剪、滚动区的范围，滚动区顶栏底下的、滑到左边浮着的面板底下的不算）：窗口的悬停底到了
    /// 它底下只画在这里面。
    pub(crate) fn clip(&self, id: NodeId) -> Rect {
        let mut clip = self.node(id).clip;
        let mut child = id;
        while let Some(parent) = self.parent(child) {
            let scrolls = self.widget(parent).overflow() == Overflow::Scroll;
            if scrolls && !self.widget(child).pinned() {
                clip = clip.intersect(self.widget(parent).scroll_view(self.node(parent).bounds));
            }
            child = parent;
        }
        match self.floating_panel() {
            Some(panel) if !self.is_within(id, panel) => {
                clip.intersect(self.beside_panel(panel, clip))
            }
            _ => clip,
        }
    }

    /// `area` 在浮着的面板 `panel` 右边的那部分。
    pub(crate) fn beside_panel(&self, panel: NodeId, area: Rect) -> Rect {
        let left = area.x.max(self.bounds(panel).right());
        Rect::from_edges(left, area.y, area.right(), area.bottom())
    }

    /// 在浮层（提示、对话框、菜单）里：悬停底不归窗口那一块管。
    pub(crate) fn in_float(&self, id: NodeId) -> bool {
        let mut current = Some(id);
        while let Some(at) = current {
            if self.layer(at).is_some() {
                return true;
            }
            current = self.parent(at);
        }
        false
    }

    /// `surface` 面上这一块下一帧要重画；变的是玻璃 `above` 上面的东西。
    pub(super) fn repaint_area(&mut self, surface: Surface, area: Rect, above: Option<NodeId>) {
        if !area.is_empty() {
            self.vacated.push(Vacated {
                surface,
                area,
                above,
            });
        }
    }

    /// 窗口的悬停底走过的 `area` 下一帧要重画。整块在一块玻璃里的画在玻璃上面（[`crate::Widget::scroll_view`]、
    /// [`Self::clip`]），底下的没变。包着面板边上的控件时伸出面板的那几像素没有画（[`Self::beside_panel`]）。
    pub(crate) fn repaint_glow(&mut self, area: Rect) {
        let area = match self.floating_panel().map(|panel| self.bounds(panel)) {
            Some(panel) if area.right() <= panel.right() => area.intersect(panel),
            _ => area,
        };
        let above = self
            .readers
            .iter()
            .copied()
            .find(|glass| self.contains(*glass) && self.bounds(*glass).contains_rect(area));
        self.repaint_area(Surface::Window, area, above);
    }

    /// 有内容滑到底下的浮着的面板（[`crate::Widget::floats`]）。
    pub(crate) fn floating_panel(&self) -> Option<NodeId> {
        self.readers
            .iter()
            .copied()
            .find(|id| self.contains(*id) && self.node(*id).laid_over)
    }

    /// 这一帧 `surface` 面上要挪的像素碰到 `area`：画在那里、不跟着内容走的（悬停底）要重画。
    pub(crate) fn shifts_pixels_in(&self, surface: Surface, area: Rect) -> bool {
        self.blits
            .iter()
            .any(|blit| blit.surface == surface && blit.area.intersects(area))
    }

    /// 从 `cover` 画起：它自己和子孙，再画每一层祖先里排在它后面的（盖在它上面的）。
    fn paint_from(&self, cover: NodeId, painter: &mut Painter, shared: &mut Shared) {
        shared.on_ground(self.ground_around(cover, shared), |shared| {
            self.paint_node(cover, painter, shared);
        });
        let mut child = cover;
        while let Some(parent) = self.parent(child) {
            shared.on_ground(self.ground_around(child, shared), |shared| {
                for sibling in self
                    .paint_order(parent)
                    .skip_while(|sibling| *sibling != child)
                    .skip(1)
                {
                    self.paint_node(sibling, painter, shared);
                }
            });
            child = parent;
        }
    }

    /// 节点垫在什么底上：窗口底上一层层叠着垫了底的祖先的。
    fn ground_around(&self, id: NodeId, shared: &Shared) -> Color {
        let Some(parent) = self.parent(id) else {
            return shared.grounds.window;
        };
        let below = self.ground_around(parent, shared);
        match self.widget(parent).ground() {
            Some(tone) => shared.ground_color(tone, below),
            None => below,
        }
    }

    /// 摆在原地的子控件（不含浮层）按画的顺序：描述里的顺序，抬起来的挪到最后、盖在别的上面。
    pub(super) fn paint_order(
        &self,
        parent: NodeId,
    ) -> impl DoubleEndedIterator<Item = NodeId> + '_ {
        let children = &self.node(parent).children;
        let in_place = move |lifted: bool| {
            children.iter().copied().filter(move |child| {
                self.layer(*child).is_none() && self.node(*child).lifted == lifted
            })
        };
        in_place(false).chain(in_place(true))
    }

    /// 让节点在兄弟们上面画（拖着的那一行），或者放回原来的顺序。它压着的兄弟换了上下，它那块重画。
    pub fn lift(&mut self, id: NodeId, lifted: bool) {
        if self.node(id).lifted == lifted {
            return;
        }
        self.node_mut(id).lifted = lifted;
        self.repaint_subtree(id);
    }

    /// 子控件从 `old` 换成 `new`：留下来的换了先后，叠着的地方换了谁在上面，不挪也得重画。在留下来的里排的
    /// 位置变了的整个重画：换了上下的两个里至少有一个位置变了，叠着的那块在它里面。
    pub(super) fn restack(&mut self, old: &[NodeId], new: &[NodeId]) {
        if old == new {
            return;
        }
        let kept = |ids: &[NodeId], others: &[NodeId]| -> Vec<NodeId> {
            ids.iter()
                .copied()
                .filter(|id| others.contains(id))
                .collect()
        };
        for (was, now) in kept(old, new).into_iter().zip(kept(new, old)) {
            if was != now {
                self.repaint_subtree(now);
            }
        }
    }

    /// 节点和子孙画的地方都重画：子孙可以画出节点外面。
    fn repaint_subtree(&mut self, id: NodeId) {
        let mut pending = vec![id];
        while let Some(next) = pending.pop() {
            self.mark_dirty(next);
            pending.extend_from_slice(&self.node(next).children);
        }
    }

    fn paint_node(&self, id: NodeId, painter: &mut Painter, shared: &mut Shared) {
        let node = self.node(id);
        if !node.aloft {
            self.paint_faded(id, node.opacity, painter, shared);
        }
    }

    /// 飞着的画在 `stage` 这一块的最上面，照样跟着它上面各层的浓淡。
    fn paint_aloft(&self, stage: NodeId, painter: &mut Painter, shared: &mut Shared) {
        for id in self.aloft_on(stage) {
            let opacity = self.opacity_within(id, Some(stage));
            shared.on_ground(self.ground_around(id, shared), |shared| {
                self.paint_faded(id, opacity, painter, shared);
            });
        }
    }

    /// `id` 连同它上面各层一共多浓，算到 `top` 里面为止；`None` 一直算到根。
    fn opacity_within(&self, id: NodeId, top: Option<NodeId>) -> f32 {
        std::iter::successors(Some(id), |at| self.parent(*at))
            .take_while(|at| Some(*at) != top)
            .map(|at| self.node(at).opacity)
            .product()
    }

    fn paint_faded(&self, id: NodeId, opacity: f32, painter: &mut Painter, shared: &mut Shared) {
        let node = self.node(id);
        if !node.extent.intersects(painter.clip()) || opacity <= 0.0 {
            return;
        }
        if opacity < 1.0 {
            return painter.faded(node.extent, opacity, |faded| {
                shared.see_through(|shared| self.paint_whole(id, faded, shared));
            });
        }
        self.paint_whole(id, painter, shared);
    }

    /// 节点自己和子孙，不管它淡没淡。
    fn paint_whole(&self, id: NodeId, painter: &mut Painter, shared: &mut Shared) {
        let node = self.node(id);
        let widget = self.widget(id);
        // 滑到浮着的面板底下的内容不画悬停底（会糊进玻璃里），面板上照常画。
        let beside = shared.underglow;
        if widget.floats() && node.laid_over {
            shared.underglow = Underglow::Window(shared.window_glow);
        }
        let area = self.paint_area(id, shared.scale);
        if area.intersects(painter.clip()) {
            let mut own = painter.clipped(area);
            let mut cx = PaintCx {
                text: &mut shared.text,
                theme: &shared.theme,
                scale: shared.scale,
                ground: shared.ground,
                laid_over: node.laid_over,
                own_ground: match widget.overflow() {
                    Overflow::Scroll => self.own_ground(id),
                    Overflow::Visible | Overflow::Cut(_) | Overflow::Clip => Rect::default(),
                },
                grounds: shared.grounds,
                composited: shared.composited,
                bounds: node.bounds,
                underglow: shared.underglow,
                keeps_glass: shared.kept_glass == Some(id),
            };
            widget.paint(&mut own, &mut cx);
        }
        let ground = widget.ground().map_or(shared.ground, |tone| {
            shared.ground_color(tone, shared.ground)
        });
        shared.on_ground(ground, |shared| match widget.overflow() {
            Overflow::Visible => {
                for child in self.paint_order(id) {
                    self.paint_node(child, painter, shared);
                }
            }
            Overflow::Cut(edge) => {
                let mut inside = painter.clipped(edge.cut(painter.clip(), node.bounds));
                for child in self.paint_order(id) {
                    self.paint_node(child, &mut inside, shared);
                }
            }
            Overflow::Clip | Overflow::Scroll => {
                let mut inside = painter.clipped(widget.clip_area(node.bounds));
                for child in self.paint_order(id) {
                    self.paint_node(child, &mut inside, shared);
                }
            }
        });
        if self.is_stage(id) {
            self.paint_aloft(id, painter, shared);
        }
        shared.underglow = beside;
    }
}
