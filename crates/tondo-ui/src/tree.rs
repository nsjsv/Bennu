//! 保留的控件树：节点放在一块连续的存储里，用编号互相引用。框架记「谁变了、谁在动、谁有
//! 焦点、谁被按住」都只是一串编号，不用为了找它们遍历整棵树。

use tondo::Rect;

use crate::element::{Element, Key};
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{Anchor, Change, Children, Layer, LayoutCx, Shared, Slot, Widget};

/// 节点的编号：位置加代数。节点删掉后位置会给新节点用，代数跟着加一，
/// 旧编号（悬停、焦点、按住还记着的）就认不出新节点，不会指错。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NodeId {
    index: u32,
    generation: u32,
}

impl NodeId {
    /// 换成一个数交给平台（弹出面的编号），能原样换回来。
    pub fn to_bits(self) -> u64 {
        u64::from(self.generation) << 32 | u64::from(self.index)
    }

    pub fn from_bits(bits: u64) -> Self {
        Self {
            index: bits as u32,
            generation: (bits >> 32) as u32,
        }
    }
}

/// 节点画在哪个面上：窗口，或者某个菜单自己一块弹出的面（以那个菜单的浮层节点认）。每个面有
/// 自己的坐标、自己的画布、自己的变化区域。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Surface {
    Window,
    Popup(NodeId),
}

/// 一块弹出面摆在哪：排版时按锚点定，交给平台去建。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PopupPlacement {
    pub float: NodeId,
    /// 锚点在哪个面上。
    pub parent: Surface,
    /// 锚点（父面的物理像素）。
    pub anchor: Rect,
    pub side: tondo::PopupSide,
    /// 整块面多大（物理像素，含影子那一圈，按整数个逻辑像素取）。
    pub size: tondo::Size,
    /// 菜单本身在面上的那一块。
    pub body: Rect,
    /// 按多大的缩放画（`size`、`body` 按它算，`anchor` 按父面的）。
    pub scale: f32,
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
    /// 在所在的面上的范围，对齐到整像素。
    bounds: Rect,
    surface: Surface,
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
    /// 它和子孙整块画多浓（淡入淡出）：1 照常，0 不画。
    opacity: f32,
    /// 在兄弟们上面画（拖着的那一行），点也先点到它。
    lifted: bool,
    animating: bool,
    /// 在收起中的菜单里（菜单自己和它开着的子菜单）：不算在树里，只是还画着。
    closing: bool,
    /// 弹出的菜单：合成器把菜单本身摆在了父面上的哪里（左上角），摆好以前不知道。
    popup_origin: Option<(i32, i32)>,
    /// 弹出的菜单：合成器说它在缩放和父面不同的屏上，按这个缩放排、画。没说就和父面一样。
    popup_scale: Option<f32>,
}

pub struct Tree<S: 'static> {
    nodes: Vec<Option<Node<S>>>,
    generations: Vec<u32>,
    free: Vec<u32>,
    root: Option<NodeId>,
    /// 要重画的节点。
    dirty: Vec<NodeId>,
    animating: Vec<NodeId>,
    /// 一直在动、现在看不见的（[`Animation::ambient`]）：排版后露出来了再接着推。
    out_of_sight: Vec<NodeId>,
    /// 删掉的节点上次画的范围、窗口的悬停底走过的地方：那里要用底下的东西重画。
    removed: Vec<(Surface, Rect)>,
    /// 这一帧排版定下的平移。
    blits: Vec<Blit>,
    /// 窗口的范围（物理像素）：浮层按它摆、裁。
    window: Rect,
    /// 窗口的缩放。
    window_scale: f32,
    /// 浮层，按画的顺序（在所有普通控件之后画，后面的在上面；子菜单在它的菜单后面）。
    floating: Vec<NodeId>,
    /// 开着的弹出面，父面在子面前面。
    popups: Vec<PopupPlacement>,
    /// 读底下像素的节点（毛玻璃）。
    readers: Vec<NodeId>,
    /// 滚动区：画自己时把整个范围清掉，压在底下的不用画。
    scrolls: Vec<NodeId>,
    /// 控件要焦点、交焦点的请求，按先后。
    focus_requests: Vec<(NodeId, bool)>,
    /// 有控件说读屏软件看得见的变了（[`Change::ACCESS`]），还没给读屏软件新树。
    access_changed: bool,
    /// 收起中的菜单（整块的那个节点）。
    closing: Vec<NodeId>,
    morphs: bounds::Morphs,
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
            out_of_sight: Vec::new(),
            removed: Vec::new(),
            blits: Vec::new(),
            window: Rect::default(),
            window_scale: 1.0,
            floating: Vec::new(),
            popups: Vec::new(),
            readers: Vec::new(),
            scrolls: Vec::new(),
            focus_requests: Vec::new(),
            access_changed: false,
            closing: Vec::new(),
            morphs: bounds::Morphs::default(),
        }
    }
}

impl<S: 'static> Tree<S> {
    fn node(&self, id: NodeId) -> &Node<S> {
        debug_assert!(self.stored(id), "编号指向活着的节点");
        self.nodes[id.index as usize]
            .as_ref()
            .expect("编号指向活着的节点")
    }

    fn node_mut(&mut self, id: NodeId) -> &mut Node<S> {
        debug_assert!(self.stored(id), "编号指向活着的节点");
        self.nodes[id.index as usize]
            .as_mut()
            .expect("编号指向活着的节点")
    }

    /// 节点在树里。收起中的菜单不算：它们只是还画着，不收事件、不排版，记着它们的（悬停、
    /// 焦点、定时）都当它们没了。
    pub fn contains(&self, id: NodeId) -> bool {
        self.stored(id) && !self.node(id).closing
    }

    /// 节点还在存储里（收起中的也算）：画、记重画区域按它。
    fn stored(&self, id: NodeId) -> bool {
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

    pub fn surface(&self, id: NodeId) -> Surface {
        self.node(id).surface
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
        self.access_changed |= change.changes_access();
    }

    /// 有控件说过读屏软件看得见的变了（说过就清掉）。
    pub(crate) fn take_access_changed(&mut self) -> bool {
        std::mem::take(&mut self.access_changed)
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
            if !self.stored(id) {
                continue;
            }
            let step = self
                .node_mut(id)
                .widget
                .as_mut()
                .expect("控件在")
                .animate(seconds);
            self.apply(id, step.change);
            if let Some(delay) = step.wake {
                wakes.push((id, delay));
            }
            if step.running && step.ambient && !self.in_sight(id) {
                self.node_mut(id).animating = false;
                self.out_of_sight.push(id);
            } else if step.running {
                self.animating.push(id);
            } else {
                self.node_mut(id).animating = false;
                if self.closing.contains(&id) {
                    self.finish_closing(id);
                }
            }
        }
        wakes
    }

    /// 画得出来：范围和可见范围有重叠。
    fn in_sight(&self, id: NodeId) -> bool {
        let node = self.node(id);
        !node.bounds.intersect(node.clip).is_empty()
    }

    /// 排完以后，一直在动、刚露出来的接着推。
    pub(crate) fn resume_in_sight(&mut self) {
        let waiting = std::mem::take(&mut self.out_of_sight);
        for id in waiting {
            if !self.stored(id) {
                continue;
            }
            if self.in_sight(id) {
                self.start_animating(id);
            } else {
                self.out_of_sight.push(id);
            }
        }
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
            surface: Surface::Window,
            clip: Rect::default(),
            extent: Rect::default(),
            measured: None,
            needs_layout: true,
            painted: None,
            dirty: false,
            opacity: 1.0,
            lifted: false,
            animating: false,
            closing: false,
            popup_origin: None,
            popup_scale: None,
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
        // 新建的控件推一步动画：出现时有过渡的（菜单淡入）从这里开始，别的推一步就停。
        self.start_animating(id);
        if self.widget(id).wants_focus() {
            self.focus_requests.push((id, true));
        }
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

    /// 从树里拿掉一棵子树。里面弹出的菜单先留着淡出（见 [`Self::begin_closing`]）。
    fn remove_subtree(&mut self, id: NodeId) {
        if matches!(self.layer(id), Some(Layer::Menu(_))) {
            return self.begin_closing(id);
        }
        let node = self.free_node(id);
        for child in node.children {
            self.remove_subtree(child);
        }
    }

    fn drop_subtree(&mut self, id: NodeId) {
        let node = self.free_node(id);
        for child in node.children {
            self.drop_subtree(child);
        }
    }

    /// 节点从存储里拿走（编号作废），它上次画的地方记下要重画。
    fn free_node(&mut self, id: NodeId) -> Node<S> {
        let node = self.nodes[id.index as usize]
            .take()
            .expect("编号指向活着的节点");
        self.generations[id.index as usize] += 1;
        if let Some(painted) = node.painted {
            self.removed.push((node.surface, painted));
        }
        self.free.push(id.index);
        node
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

    /// 排版中途给子控件换上新描述，和重新生成描述时一样对上新旧：同一种控件、同一个 key 就留着
    /// 原来的节点只动变了的；换了种类或 key 就是新的一个（原来的删掉、换掉父控件里的那一项）。
    /// 返回现在的节点。
    pub fn update(&mut self, id: NodeId, element: Element<S>, app: &S) -> NodeId {
        let parent = self.parent(id);
        let now = self.reconcile(Some(id), element, parent, app);
        if let (true, Some(parent)) = (now != id, parent) {
            for child in &mut self.node_mut(parent).children {
                if *child == id {
                    *child = now;
                }
            }
        }
        now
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
            // 弹出的菜单按它自己的缩放排（合成器说它在另一块屏上时），长度都换成它的。
            let owner_scale = shared.scale;
            let scale = match layer {
                Layer::Menu(_) => self.node(child).popup_scale.unwrap_or(owner_scale),
                _ => owner_scale,
            };
            let to_window = scale / self.window_scale;
            let window = Extent::new(
                self.window.width as f32 * to_window,
                self.window.height as f32 * to_window,
            );
            let below_whole = Anchor {
                area: None,
                side: tondo::PopupSide::Below,
            };
            let min_width = if layer == Layer::Menu(below_whole) {
                (size.width * scale / owner_scale).min(window.width)
            } else {
                0.0
            };
            let float = Constraints {
                min: Extent::new(min_width, 0.0),
                max: window,
            };
            shared.scale = scale;
            self.layout_node(child, float, shared, app);
            shared.scale = owner_scale;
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

    #[cfg(test)]
    pub(crate) fn opacity(&self, id: NodeId) -> f32 {
        self.node(id).opacity
    }

    /// 节点和子孙整块画多浓。变了的话它们的像素都变了，整棵子树重画。
    pub fn fade(&mut self, id: NodeId, opacity: f32) {
        if self.node(id).opacity == opacity {
            return;
        }
        self.node_mut(id).opacity = opacity;
        let mut pending = vec![id];
        while let Some(next) = pending.pop() {
            self.mark_dirty(next);
            pending.extend_from_slice(&self.node(next).children);
        }
    }

    /// `surface` 面上从根到最深的、范围里有这一点的那一串节点。窗口上的浮层在最上面，先找，提示
    /// 让指针穿过去；弹出面上的那一串从挂着菜单的控件一路接上来，事件照样往上交。
    pub fn hit(&self, surface: Surface, x: f64, y: f64) -> Vec<NodeId> {
        if let Surface::Popup(float) = surface {
            if !self.contains(float) {
                return Vec::new();
            }
            let mut path = self
                .parent(float)
                .map(|parent| self.path_to(parent))
                .unwrap_or_default();
            return if self.hit_node(float, x, y, &mut path) {
                path
            } else {
                Vec::new()
            };
        }
        for float in self.floating.iter().rev() {
            if !self.contains(*float)
                || self.surface(*float) != Surface::Window
                || matches!(
                    self.layer(*float),
                    Some(Layer::Tip | Layer::Dialog { modal: false })
                )
            {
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
        for child in self.paint_order(id).rev() {
            if self.hit_node(child, x, y, path) {
                break;
            }
        }
        true
    }

    /// 按树的顺序列出能拿焦点的节点（Tab 换焦点用）；对话框开着时只列它里面的。
    pub fn focusable(&self) -> Vec<NodeId> {
        let mut found = Vec::new();
        if let Some(scope) = self.open_dialog().or(self.root) {
            self.collect_into(
                scope,
                &|widget: &dyn Widget<S>| widget.focusable(),
                &mut found,
            );
        }
        found
    }

    /// 开着的对话框（好几个时取描述里最后那个，它画在最上面）。
    pub fn open_dialog(&self) -> Option<NodeId> {
        self.collect(|widget| widget.layer() == Some(Layer::Dialog { modal: true }))
            .pop()
    }

    /// `id` 在 `ancestor` 里面（或者就是它）。
    pub fn is_within(&self, id: NodeId, ancestor: NodeId) -> bool {
        let mut current = Some(id);
        while let Some(node) = current {
            if node == ancestor {
                return true;
            }
            current = self.parent(node);
        }
        false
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

#[path = "tree_access.rs"]
mod access;
#[path = "tree_bounds.rs"]
mod bounds;

#[path = "tree_paint.rs"]
mod paint;

#[path = "tree_popups.rs"]
mod popups;

use bounds::Blit;
