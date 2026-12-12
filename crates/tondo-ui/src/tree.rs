//! 保留的控件树：节点放在一块连续的存储里，用编号互相引用。框架记「谁变了、谁在动、谁有
//! 焦点、谁被按住」都只是一串编号，不用为了找它们遍历整棵树。

use tondo::{Painter, Rect};

use crate::element::{Element, Key};
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{Change, Children, Layer, LayoutCx, Overflow, PaintCx, Shared, Slot, Widget};

/// 节点的编号：位置加代数。节点删掉后位置会给新节点用，代数跟着加一，
/// 旧编号（悬停、焦点、按住还记着的）就认不出新节点，不会指错。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NodeId {
    index: u32,
    generation: u32,
}

struct Node<S: 'static> {
    /// 排版、处理事件时临时取出来（控件要通过上下文改树），平时一定在。
    widget: Option<Box<dyn Widget<S>>>,
    key: Option<Key>,
    parent: Option<NodeId>,
    children: Vec<NodeId>,
    /// 离父控件左上角多远（物理像素，小数）。
    origin: (f32, f32),
    size: Extent,
    /// 在窗口里的范围，对齐到整像素。
    bounds: Rect,
    /// 祖先裁出来的可见范围：画不到外面，重画区域也不用超出它。
    clip: Rect,
    /// 上次在什么约束下排出多大：约束一样、没标记要重排，就直接用。
    measured: Option<(Constraints, Extent)>,
    needs_layout: bool,
    /// 它的像素现在在画布上的哪一块（含画出去的那一圈）。
    painted: Option<Rect>,
    /// 它和子孙（不含浮层）画得到的整块：子控件的影子、光晕会画到父控件外面，重画一块区域时
    /// 按它决定要不要往下找，不能按父控件自己的范围。
    extent: Rect,
    /// 已经记在要重画的里面了，不重复记。
    dirty: bool,
    animating: bool,
}

pub struct Tree<S: 'static> {
    nodes: Vec<Option<Node<S>>>,
    generations: Vec<u32>,
    free: Vec<u32>,
    root: Option<NodeId>,
    /// 要重画的节点。
    dirty: Vec<NodeId>,
    animating: Vec<NodeId>,
    /// 删掉的节点上次画的范围：那里要用底下的东西重画。
    removed: Vec<Rect>,
    /// 这一帧排版定下的平移。
    blits: Vec<Blit>,
    /// 窗口的范围（物理像素）：浮层按它摆、裁。
    window: Rect,
    /// 浮层，按画的顺序（在所有普通控件之后画，后面的在上面）。
    floating: Vec<NodeId>,
    /// 读底下像素的节点（毛玻璃）。
    readers: Vec<NodeId>,
    /// 控件要焦点、交焦点的请求，按先后。
    focus_requests: Vec<(NodeId, bool)>,
}

impl<S: 'static> Default for Tree<S> {
    fn default() -> Self {
        Self {
            nodes: Vec::new(),
            generations: Vec::new(),
            free: Vec::new(),
            root: None,
            dirty: Vec::new(),
            animating: Vec::new(),
            removed: Vec::new(),
            blits: Vec::new(),
            window: Rect::default(),
            floating: Vec::new(),
            readers: Vec::new(),
            focus_requests: Vec::new(),
        }
    }
}

impl<S: 'static> Tree<S> {
    fn node(&self, id: NodeId) -> &Node<S> {
        debug_assert!(self.contains(id), "编号指向活着的节点");
        self.nodes[id.index as usize]
            .as_ref()
            .expect("编号指向活着的节点")
    }

    fn node_mut(&mut self, id: NodeId) -> &mut Node<S> {
        debug_assert!(self.contains(id), "编号指向活着的节点");
        self.nodes[id.index as usize]
            .as_mut()
            .expect("编号指向活着的节点")
    }

    pub fn contains(&self, id: NodeId) -> bool {
        self.nodes
            .get(id.index as usize)
            .is_some_and(Option::is_some)
            && self.generations[id.index as usize] == id.generation
    }

    pub fn widget(&self, id: NodeId) -> &dyn Widget<S> {
        self.node(id)
            .widget
            .as_deref()
            .expect("控件不在排版或事件中途")
    }

    pub fn bounds(&self, id: NodeId) -> Rect {
        self.node(id).bounds
    }

    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).parent
    }

    pub fn children(&self, id: NodeId) -> &[NodeId] {
        &self.node(id).children
    }

    pub fn frame(&self, id: NodeId) -> Frame {
        self.widget(id).frame()
    }

    fn layer(&self, id: NodeId) -> Option<Layer> {
        self.widget(id).layer()
    }

    /// 从根到某个节点的那一串。
    pub fn path_to(&self, id: NodeId) -> Vec<NodeId> {
        let mut path = vec![id];
        let mut current = self.parent(id);
        while let Some(parent) = current {
            path.push(parent);
            current = self.parent(parent);
        }
        path.reverse();
        path
    }

    /// 最上面那个开着的菜单。
    pub fn open_menu(&self) -> Option<NodeId> {
        self.floating
            .iter()
            .rev()
            .copied()
            .find(|id| self.contains(*id) && self.layer(*id) == Some(Layer::Menu))
    }

    /// 取出控件交给它自己处理（它可能要通过上下文改树），处理完用 [`Self::put_widget`] 放回。
    pub fn take_widget(&mut self, id: NodeId) -> Box<dyn Widget<S>> {
        self.node_mut(id).widget.take().expect("控件没被别人取走")
    }

    pub fn put_widget(&mut self, id: NodeId, widget: Box<dyn Widget<S>>) {
        self.node_mut(id).widget = Some(widget);
    }

    /// 控件的样子或尺寸变了。
    pub fn apply(&mut self, id: NodeId, change: Change) {
        if change.repaints() {
            self.mark_dirty(id);
        }
        if change.relayouts() {
            self.mark_layout(id);
        }
        if change.animates() {
            self.start_animating(id);
        }
        if let Some(wanted) = change.focus() {
            self.focus_requests.push((id, wanted));
        }
    }

    pub fn take_focus_requests(&mut self) -> Vec<(NodeId, bool)> {
        std::mem::take(&mut self.focus_requests)
    }

    fn mark_dirty(&mut self, id: NodeId) {
        let node = self.node_mut(id);
        if !node.dirty {
            node.dirty = true;
            self.dirty.push(id);
        }
    }

    /// 要重排：一路往上标，碰到已经标过的就停（它的祖先一定也标过）。
    fn mark_layout(&mut self, id: NodeId) {
        let mut current = Some(id);
        while let Some(id) = current {
            let node = self.node_mut(id);
            if node.needs_layout && node.measured.is_none() {
                break;
            }
            node.needs_layout = true;
            node.measured = None;
            current = node.parent;
        }
    }

    /// 缩放变了：所有节点都要按新的缩放重排（排好的字也要重排）。
    pub fn invalidate_layout(&mut self) {
        for node in self.nodes.iter_mut().flatten() {
            node.needs_layout = true;
            node.measured = None;
        }
    }

    pub fn needs_layout(&self) -> bool {
        self.root.is_some_and(|root| self.node(root).needs_layout)
    }

    /// 这个节点有动画要推。
    pub fn start_animating(&mut self, id: NodeId) {
        let node = self.node_mut(id);
        if !node.animating {
            node.animating = true;
            self.animating.push(id);
        }
    }

    pub fn is_animating(&self) -> bool {
        !self.animating.is_empty()
    }

    pub fn has_damage(&self) -> bool {
        !self.dirty.is_empty() || !self.removed.is_empty()
    }

    /// 推进所有在动的节点，看得出变化的标记重画，停了的不再推。返回停下以后要过多久叫醒的。
    pub fn animate(&mut self, seconds: f64) -> Vec<(NodeId, std::time::Duration)> {
        let animating = std::mem::take(&mut self.animating);
        let mut wakes = Vec::new();
        for id in animating {
            if !self.contains(id) {
                continue;
            }
            let step = self
                .node_mut(id)
                .widget
                .as_mut()
                .expect("控件在")
                .animate(seconds);
            self.apply(id, step.change);
            if step.running {
                self.animating.push(id);
            } else {
                self.node_mut(id).animating = false;
            }
            if let Some(delay) = step.wake {
                wakes.push((id, delay));
            }
        }
        wakes
    }

    /// 用新描述更新整棵树。
    pub fn reconcile_root(&mut self, element: Element<S>, app: &S) {
        let root = self.reconcile(self.root, element, None, app);
        self.root = Some(root);
    }

    /// 同一种控件、同一个 key 就沿用原来的节点，换上新属性；否则整棵子树换掉。
    fn reconcile(
        &mut self,
        existing: Option<NodeId>,
        element: Element<S>,
        parent: Option<NodeId>,
        app: &S,
    ) -> NodeId {
        let reusable = existing.filter(|id| {
            let node = self.node(*id);
            node.key == element.key
                && node
                    .widget
                    .as_deref()
                    .map(|widget| widget.as_any().type_id())
                    == Some(element.widget.as_any().type_id())
        });
        let Some(id) = reusable else {
            if let Some(old) = existing {
                self.remove_subtree(old);
            }
            return self.create(element, parent, app);
        };
        let mut widget = self.take_widget(id);
        let change = widget.merge(element.widget);
        let children = widget.children(app);
        self.put_widget(id, widget);
        self.apply(id, change);
        match children {
            Children::Given => self.reconcile_children(id, element.children, app),
            Children::New(children) => self.reconcile_children(id, children, app),
            Children::Keep => {}
        }
        id
    }

    fn create(&mut self, element: Element<S>, parent: Option<NodeId>, app: &S) -> NodeId {
        let node = Node {
            widget: Some(element.widget),
            key: element.key,
            parent,
            children: Vec::new(),
            origin: (0.0, 0.0),
            size: Extent::ZERO,
            bounds: Rect::default(),
            clip: Rect::default(),
            extent: Rect::default(),
            measured: None,
            needs_layout: true,
            painted: None,
            dirty: false,
            animating: false,
        };
        let index = match self.free.pop() {
            Some(slot) => {
                self.nodes[slot as usize] = Some(node);
                slot
            }
            None => {
                self.nodes.push(Some(node));
                self.generations.push(0);
                self.nodes.len() as u32 - 1
            }
        };
        let id = NodeId {
            index,
            generation: self.generations[index as usize],
        };
        self.mark_dirty(id);
        if let Some(parent) = parent {
            self.mark_layout(parent);
        }
        let mut widget = self.take_widget(id);
        let children = widget.children(app);
        self.put_widget(id, widget);
        let children = match children {
            Children::Given => element.children,
            Children::New(children) => children,
            Children::Keep => Vec::new(),
        };
        let created: Vec<NodeId> = children
            .into_iter()
            .map(|child| self.create(child, Some(id), app))
            .collect();
        self.node_mut(id).children = created;
        id
    }

    fn remove_subtree(&mut self, id: NodeId) {
        let node = self.nodes[id.index as usize]
            .take()
            .expect("编号指向活着的节点");
        self.generations[id.index as usize] += 1;
        if let Some(painted) = node.painted {
            self.removed.push(painted);
        }
        for child in node.children {
            self.remove_subtree(child);
        }
        self.free.push(id.index);
    }

    /// 子控件换成这几个：有 key 的按 key 对上原来的，没 key 的按在没 key 的兄弟里的位置。
    fn reconcile_children(&mut self, parent: NodeId, elements: Vec<Element<S>>, app: &S) {
        let old = std::mem::take(&mut self.node_mut(parent).children);
        let mut unused: Vec<Option<NodeId>> = old.iter().copied().map(Some).collect();
        let unkeyed: Vec<usize> = old
            .iter()
            .enumerate()
            .filter(|(_, id)| self.node(**id).key.is_none())
            .map(|(index, _)| index)
            .collect();
        let mut next_unkeyed = 0;
        let mut children = Vec::with_capacity(elements.len());
        for element in elements {
            let slot = match element.key {
                Some(key) => old.iter().position(|id| self.node(*id).key == Some(key)),
                None => {
                    let slot = unkeyed.get(next_unkeyed).copied();
                    next_unkeyed += 1;
                    slot
                }
            };
            let existing = slot.and_then(|slot| unused[slot].take());
            children.push(self.reconcile(existing, element, Some(parent), app));
        }
        for leftover in unused.into_iter().flatten() {
            self.remove_subtree(leftover);
        }
        if children != old {
            self.mark_layout(parent);
        }
        self.node_mut(parent).children = children;
    }

    /// 排版中途给子控件换上新描述（滚动条按滚动位置换样子）。只能换成同一种控件：换了种类
    /// 节点会换掉，父控件手里的编号就不对了。
    pub fn update(&mut self, id: NodeId, element: Element<S>, app: &S) {
        let parent = self.parent(id);
        let same = self.reconcile(Some(id), element, parent, app);
        debug_assert_eq!(same, id, "只能换成同一种控件");
    }

    /// 排版中途换掉子控件（列表滚到新的几行）：留下的原样留着，没留下的删掉，新的建出来。
    pub fn set_children(&mut self, parent: NodeId, slots: Vec<Slot<S>>, app: &S) {
        let old = std::mem::take(&mut self.node_mut(parent).children);
        let kept: Vec<NodeId> = slots
            .iter()
            .filter_map(|slot| match slot {
                Slot::Keep(id) => Some(*id),
                Slot::New(_) => None,
            })
            .collect();
        for id in old {
            if !kept.contains(&id) {
                self.remove_subtree(id);
            }
        }
        let children = slots
            .into_iter()
            .map(|slot| match slot {
                Slot::Keep(id) => id,
                Slot::New(element) => self.create(element, Some(parent), app),
            })
            .collect();
        self.node_mut(parent).children = children;
    }

    /// 排一个节点：约束和上次一样、又没标记要重排，就用上次的结果。
    pub fn layout_node(
        &mut self,
        id: NodeId,
        constraints: Constraints,
        shared: &mut Shared,
        app: &S,
    ) -> Extent {
        let node = self.node(id);
        if !node.needs_layout {
            if let Some((measured, size)) = node.measured {
                if measured == constraints {
                    return size;
                }
            }
        }
        let mut widget = self.take_widget(id);
        let size = {
            let mut cx = LayoutCx {
                tree: self,
                node: id,
                shared,
                app,
            };
            widget.layout(&mut cx, constraints)
        };
        self.put_widget(id, widget);
        // 浮层不占地方，父控件不排它们；它们在窗口里多大都行，菜单至少和挂着它的控件一样宽。
        for index in 0..self.node(id).children.len() {
            let child = self.node(id).children[index];
            let Some(layer) = self.layer(child) else {
                continue;
            };
            let window = Extent::new(self.window.width as f32, self.window.height as f32);
            let min_width = if layer == Layer::Menu {
                size.width.min(window.width)
            } else {
                0.0
            };
            let float = Constraints {
                min: Extent::new(min_width, 0.0),
                max: window,
            };
            self.layout_node(child, float, shared, app);
        }
        let node = self.node_mut(id);
        node.needs_layout = false;
        node.measured = Some((constraints, size));
        node.size = size;
        size
    }

    pub fn place(&mut self, id: NodeId, x: f32, y: f32) {
        self.node_mut(id).origin = (x, y);
    }

    /// 按树的顺序画所有和画笔裁剪范围相交的节点。
    /// 重画画笔裁剪范围这一块：先清成窗口底色，按树的顺序画所有和它相交的节点，最后画浮层。
    /// 整块都在一个滚动区里时（列表里一行变了），滚动区自己会把整块清掉，底下的窗口底、卡片
    /// 不用再画，直接从滚动区画起，再画按顺序盖在它上面的。
    pub fn paint(&self, painter: &mut Painter, shared: &mut Shared) {
        let Some(root) = self.root else {
            return;
        };
        match self.scroll_covering(root, painter.clip()) {
            Some(cover) => {
                self.paint_from(cover, painter, shared);
                self.paint_floats(painter, shared);
            }
            None => self.paint_everything(painter, shared),
        }
    }

    /// 不挑起点，清成窗口底色以后从根画起：测试拿它当标准答案，核对省掉的那些是不是真能省。
    pub fn paint_everything(&self, painter: &mut Painter, shared: &mut Shared) {
        let clip = painter.clip();
        painter.clear(clip, shared.window);
        if let Some(root) = self.root {
            self.paint_node(root, painter, shared);
        }
        self.paint_floats(painter, shared);
    }

    fn paint_floats(&self, painter: &mut Painter, shared: &mut Shared) {
        for float in &self.floating {
            if self.contains(*float) {
                self.paint_node(*float, painter, shared);
            }
        }
    }

    /// 盖住整个 `clip` 的最深的滚动区：沿着范围盖住 `clip` 的子控件往下找（同层先找上面的）。
    fn scroll_covering(&self, root: NodeId, clip: Rect) -> Option<NodeId> {
        let mut found = None;
        let mut current = root;
        loop {
            let node = self.node(current);
            if self.widget(current).overflow() == Overflow::Scroll
                && node.bounds.intersect(node.clip).contains_rect(clip)
            {
                found = Some(current);
            }
            let next = node.children.iter().rev().copied().find(|child| {
                self.layer(*child).is_none() && self.node(*child).bounds.contains_rect(clip)
            });
            match next {
                Some(child) => current = child,
                None => return found,
            }
        }
    }

    /// 从 `cover` 画起：它自己和子孙，再画每一层祖先里排在它后面的（盖在它上面的）。
    fn paint_from(&self, cover: NodeId, painter: &mut Painter, shared: &mut Shared) {
        self.paint_node(cover, painter, shared);
        let mut child = cover;
        while let Some(parent) = self.parent(child) {
            let siblings = &self.node(parent).children;
            let after = siblings
                .iter()
                .position(|sibling| *sibling == child)
                .map_or(siblings.len(), |index| index + 1);
            for sibling in &siblings[after..] {
                if self.layer(*sibling).is_none() {
                    self.paint_node(*sibling, painter, shared);
                }
            }
            child = parent;
        }
    }

    fn paint_node(&self, id: NodeId, painter: &mut Painter, shared: &mut Shared) {
        let node = self.node(id);
        if !node.extent.intersects(painter.clip()) {
            return;
        }
        let widget = self.widget(id);
        let area = self.paint_area(id, shared.scale);
        if area.intersects(painter.clip()) {
            let mut own = painter.clipped(area);
            let mut cx = PaintCx {
                text: &mut shared.text,
                theme: &shared.theme,
                scale: shared.scale,
                window: shared.window,
                bounds: node.bounds,
            };
            widget.paint(&mut own, &mut cx);
        }
        let in_place = node
            .children
            .iter()
            .filter(|child| self.layer(**child).is_none());
        match widget.overflow() {
            Overflow::Visible => {
                for child in in_place {
                    self.paint_node(*child, painter, shared);
                }
            }
            Overflow::Clip | Overflow::Scroll => {
                let mut inside = painter.clipped(node.bounds);
                for child in in_place {
                    self.paint_node(*child, &mut inside, shared);
                }
            }
        }
    }

    /// 从根到最深的、范围里有这一点的那一串节点。浮层在最上面，先找；提示让指针穿过去。
    pub fn hit(&self, x: f64, y: f64) -> Vec<NodeId> {
        for float in self.floating.iter().rev() {
            if !self.contains(*float) || self.layer(*float) == Some(Layer::Tip) {
                continue;
            }
            let mut path = self
                .parent(*float)
                .map(|parent| self.path_to(parent))
                .unwrap_or_default();
            if self.hit_node(*float, x, y, &mut path) {
                return path;
            }
        }
        let mut path = Vec::new();
        if let Some(root) = self.root {
            self.hit_node(root, x, y, &mut path);
        }
        path
    }

    fn hit_node(&self, id: NodeId, x: f64, y: f64, path: &mut Vec<NodeId>) -> bool {
        let node = self.node(id);
        if !node.bounds.contains(x, y) {
            return false;
        }
        path.push(id);
        for child in node.children.iter().rev() {
            if self.layer(*child).is_none() && self.hit_node(*child, x, y, path) {
                break;
            }
        }
        true
    }

    /// 按树的顺序列出能拿焦点的节点（Tab 换焦点用）。
    pub fn focusable(&self) -> Vec<NodeId> {
        self.collect(|widget| widget.focusable())
    }

    /// 按树的顺序列出控件满足条件的节点。
    pub fn collect(&self, wanted: impl Fn(&dyn Widget<S>) -> bool) -> Vec<NodeId> {
        let mut found = Vec::new();
        if let Some(root) = self.root {
            self.collect_into(root, &wanted, &mut found);
        }
        found
    }

    fn collect_into(
        &self,
        id: NodeId,
        wanted: &impl Fn(&dyn Widget<S>) -> bool,
        found: &mut Vec<NodeId>,
    ) {
        if wanted(self.widget(id)) {
            found.push(id);
        }
        for child in self.children(id) {
            self.collect_into(*child, wanted, found);
        }
    }
}

#[path = "tree_bounds.rs"]
mod bounds;

use bounds::Blit;
