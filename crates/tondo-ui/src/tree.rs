//! 保留的控件树：节点放在一块连续的存储里，用编号互相引用。框架记「谁变了、谁在动、谁有
//! 焦点、谁被按住」都只是一串编号，不用为了找它们遍历整棵树。

use tondo::Rect;

use crate::element::Key;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{Anchor, Change, Farewell, Layer, LayoutCx, PointerReach, Shared, Widget};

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
    keyboard_target: bool,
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
    /// 底上的花样上次在哪（[`Widget::pattern_origin`]）。
    pattern: Option<(i32, i32)>,
    /// 它和子孙（不含浮层）画得到的整块：子控件的影子、光晕会画到父控件外面，重画一块区域时
    /// 按它决定要不要往下找，不能按父控件自己的范围。
    extent: Rect,
    /// 上一遍站在哪算好的范围，之后它和里面的都没变；没有的下一遍要重新算（[`Tree::unsettle`]）。
    settled: Option<Standing>,
    /// 它是哪个飞的东西在 [`flights::Morphs`] 里的那一份。
    drawn_as: Option<Key>,
    /// 已经记在要重画的里面了，不重复记。
    dirty: bool,
    /// 它和子孙整块画多浓（淡入淡出）：1 照常，0 不画。
    opacity: f32,
    /// 上面这么高的一截（物理像素）被裁掉了（[`Tree::cut`]）。
    cut: i32,
    /// 正在路上，离最后的地方还差多远（[`Tree::detour`]）。
    detour: (i32, i32),
    /// 里面的内容不能滑到它外面去（[`Tree::confine`]）。
    confined: bool,
    /// 在兄弟们上面画（拖着的那一行），点也先点到它。
    lifted: bool,
    /// 底下还露着别的、自己不垫底：画在换走的内容上面（[`Tree::lay_over`]），或者有内容滑到它底下
    /// （[`Widget::floats`]）。
    laid_over: bool,
    /// 正从别处飞过来的 [`crate::morph`]：不和兄弟一起画，等那一块（[`Tree::lay_over`]）别的都画完了画在最上面。
    aloft: bool,
    /// 正在退场（收起的内容、换走的页）：照常排、画，但点不到、Tab 不到、读屏不念。里面的回调是退场前的，
    /// 点了会发过时的消息。整棵子树一起设（[`Tree::set_inert`]）。
    inert: bool,
    /// 换走了的内容（[`Tree::freeze`]）：停在换走时的样子，不再排、不再推动画。
    frozen: bool,
    /// 换走时在窗口里的哪儿（左上角）：装它的那一格挪走了，它还在原处淡掉。只有换走的那一整块的根有。
    left_at: Option<(f32, f32)>,
    animating: bool,
    /// 在收起中的菜单里（菜单自己和它开着的子菜单）：不算在树里，只是还画着。
    closing: bool,
    /// 弹出的菜单：合成器把菜单本身摆在了父面上的哪里（左上角），摆好以前不知道。
    popup_origin: Option<(i32, i32)>,
    /// 弹出的菜单：合成器说它在缩放和父面不同的屏上，按这个缩放排、画。没说就和父面一样。
    popup_scale: Option<f32>,
}

/// 没有节点标着、要用底下的东西重画的一块。
struct Vacated {
    surface: Surface,
    area: Rect,
    /// 变的是哪块玻璃上面的东西（玻璃底下的没变）；说不准的当底下也变了。
    above: Option<NodeId>,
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
    vacated: Vec<Vacated>,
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
    /// 窗口的画布上最近糊的是哪块玻璃：它底下没变时直接再用（[`tondo::Painter::blur_again`]）。
    kept_glass: Option<NodeId>,
    /// 滚动区：画自己时把整个范围清掉，压在底下的不用画。
    scrolls: Vec<NodeId>,
    /// 内容正滑出自己的范围的（[`Widget::clip_area`]），连同滑出去以后的那一块。
    slid_out: Vec<(NodeId, Rect)>,
    /// 有控件把新内容留到排版时才换上（[`Children::Keep`]）：在那之前树上还是照应用以前的状态生成的旧内容。
    awaits_swap: bool,
    /// 控件要焦点、交焦点的请求，按先后。
    focus_requests: Vec<(NodeId, bool)>,
    /// 只排了露出来的那些的控件（[`Widget::unfold`]）。
    unfolding: Vec<NodeId>,
    /// 要露出自己里面一块的控件，排完版以后处理。
    reveal_requests: Vec<NodeId>,
    /// 有控件说读屏软件看得见的变了（[`Change::ACCESS`]），还没给读屏软件新树。
    access_changed: bool,
    /// 收起中的菜单（整块的那个节点）。
    closing: Vec<NodeId>,
    /// 退场的、拿掉的控件要告诉应用的（[`crate::widget::Leaving::tell`]），排完版再说。
    farewells: Vec<Farewell<S>>,
    morphs: flights::Morphs,
    /// 上一遍定范围走到了几个节点。
    #[cfg(test)]
    pub(crate) walked: usize,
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
            vacated: Vec::new(),
            kept_glass: None,
            blits: Vec::new(),
            window: Rect::default(),
            window_scale: 1.0,
            floating: Vec::new(),
            popups: Vec::new(),
            readers: Vec::new(),
            scrolls: Vec::new(),
            slid_out: Vec::new(),
            awaits_swap: false,
            focus_requests: Vec::new(),
            unfolding: Vec::new(),
            reveal_requests: Vec::new(),
            access_changed: false,
            closing: Vec::new(),
            farewells: Vec::new(),
            morphs: flights::Morphs::default(),
            #[cfg(test)]
            walked: 0,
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
        if change.reveals() {
            self.reveal_requests.push(id);
        }
        self.access_changed |= change.changes_access();
    }

    /// 有控件说过读屏软件看得见的变了（说过就清掉）。
    pub(crate) fn take_access_changed(&mut self) -> bool {
        std::mem::take(&mut self.access_changed)
    }

    /// 给标着「键盘给这里」、不在退场的控件记一个要焦点（[`crate::Element::keyboard_target`]）；答有没有这样的。
    pub(crate) fn want_keyboard_target(&mut self) -> bool {
        let target = self.nodes.iter().enumerate().find_map(|(index, node)| {
            let node = node.as_ref()?;
            (node.keyboard_target && !node.inert).then(|| NodeId {
                index: index as u32,
                generation: self.generations[index],
            })
        });
        self.focus_requests.extend(target.map(|id| (id, true)));
        target.is_some()
    }

    pub(crate) fn has_reveal_requests(&self) -> bool {
        !self.reveal_requests.is_empty()
    }

    pub(crate) fn take_reveal_requests(&mut self) -> Vec<NodeId> {
        std::mem::take(&mut self.reveal_requests)
    }

    fn mark_dirty(&mut self, id: NodeId) {
        self.unsettle(id);
        let node = self.node_mut(id);
        if !node.dirty {
            node.dirty = true;
            self.dirty.push(id);
        }
    }

    /// 要重排：一路往上标，碰到已经标过的就停（它的祖先一定也标过）。
    fn mark_layout(&mut self, id: NodeId) {
        self.unsettle(id);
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

    /// 树上还有没换下来的旧内容：输入落在它上面，会拿旧的回调问应用现在的状态，要先排一遍版。
    pub fn awaits_swap(&self) -> bool {
        self.awaits_swap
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
        !self.dirty.is_empty() || !self.vacated.is_empty()
    }

    /// 推进所有在动的节点，看得出变化的标记重画，停了的不再推。返回停下以后要过多久叫醒的。
    pub fn animate(&mut self, seconds: f64) -> Vec<(NodeId, std::time::Duration)> {
        let animating = std::mem::take(&mut self.animating);
        let mut wakes = Vec::new();
        for id in animating {
            if !self.stored(id) || self.node(id).frozen {
                continue;
            }
            let step = self
                .node_mut(id)
                .widget
                .as_mut()
                .expect("控件在")
                .animate(seconds);
            self.apply(id, step.change);
            if let Some(area) = step.repaint {
                let node = self.node(id);
                let area = area
                    .translate(node.bounds.x, node.bounds.y)
                    .intersect(node.clip);
                self.repaint_area(node.surface, area, self.glass_around(id));
            }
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

    /// 排一个节点：约束和上次一样、又没标记要重排，就用上次的结果。
    pub fn layout_node(
        &mut self,
        id: NodeId,
        constraints: Constraints,
        shared: &mut Shared,
        app: &S,
    ) -> Extent {
        let node = self.node(id);
        if node.frozen {
            return node.size;
        }
        if !node.needs_layout {
            if let Some((measured, size)) = node.measured {
                if measured == constraints {
                    return size;
                }
            }
        }
        self.unsettle(id);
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
        // 浮层不占地方，父控件不排它们；它们在窗口里多大都行，菜单、窗口里的下拉至少和挂着它的控件一样宽。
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
            let min_width = match layer {
                Layer::Menu(anchor) if anchor == below_whole => {
                    (size.width * scale / owner_scale).min(window.width)
                }
                Layer::Dropdown => size.width.min(window.width),
                Layer::Menu(_)
                | Layer::Tip
                | Layer::Above { .. }
                | Layer::Carried { .. }
                | Layer::Over { .. }
                | Layer::Notice { .. }
                | Layer::Dialog { .. } => 0.0,
            };
            let float = Constraints {
                min: Extent::new(min_width, 0.0),
                max: window,
            };
            shared.scale = scale;
            self.layout_node(child, float, shared, app);
            shared.scale = owner_scale;
        }
        // 路上的一帧排得粗，同样的大小落下以后还要再排一遍。
        let measured = self.passing().is_none().then_some((constraints, size));
        let node = self.node_mut(id);
        node.needs_layout = false;
        node.measured = measured;
        node.size = size;
        size
    }

    pub fn place(&mut self, id: NodeId, x: f32, y: f32) {
        if self.node(id).origin != (x, y) {
            self.node_mut(id).origin = (x, y);
            self.unsettle(id);
        }
    }

    #[cfg(test)]
    pub(crate) fn opacity(&self, id: NodeId) -> f32 {
        self.node(id).opacity
    }

    /// 节点和子孙在退场：点不到、Tab 不到、读屏不念（见 `Node::inert`）。
    pub fn set_inert(&mut self, id: NodeId, inert: bool) {
        if self.node(id).inert == inert {
            return;
        }
        let mut pending = vec![id];
        while let Some(next) = pending.pop() {
            self.node_mut(next).inert = inert;
            pending.extend_from_slice(&self.node(next).children);
            if inert {
                let mut widget = self.take_widget(next);
                let leaving = widget.leave();
                self.put_widget(next, widget);
                self.apply(next, leaving.change);
                self.farewells.extend(leaving.tell);
            }
        }
        self.access_changed = true;
    }

    /// 换走了的内容（[`crate::swap`]）停在现在的样子，只等着淡掉：不再排、不再推动画，也点不到。它是照换走之前的
    /// 应用状态生成的，应用已经变了，再排就会拿旧的回调问新的状态。里面开着的菜单收起：点了没用，刚要开、还没排过的
    /// 更没有大小可以交给合成器。
    pub(crate) fn freeze(&mut self, id: NodeId) {
        self.set_inert(id, true);
        let mut pending = vec![id];
        while let Some(next) = pending.pop() {
            let (menus, rest) = std::mem::take(&mut self.node_mut(next).children)
                .into_iter()
                .partition::<Vec<_>, _>(|child| matches!(self.layer(*child), Some(Layer::Menu(_))));
            for menu in menus {
                self.begin_closing(menu);
            }
            pending.extend_from_slice(&rest);
            let node = self.node_mut(next);
            node.frozen = true;
            node.children = rest;
            self.unsettle(next);
        }
        self.morphs.lose_some();
    }

    /// 退场的、拿掉的控件要告诉应用的，取走。
    pub(crate) fn take_farewells(&mut self) -> Vec<Farewell<S>> {
        std::mem::take(&mut self.farewells)
    }

    /// 换走的 `id` 留在窗口里现在的地方，装它的挪到哪都不跟着。
    pub(crate) fn leave_in_place(&mut self, id: NodeId) {
        let bounds = self.bounds(id);
        self.node_mut(id).left_at = Some((bounds.x as f32, bounds.y as f32));
        self.unsettle(id);
    }

    /// 换来的 `id` 画在正在淡掉的旧内容上面，里面的滚动区不清底（[`crate::widget::PaintCx::lay_ground`]），旧的从空处
    /// 露出来；里面飞着的画在最上面，左右不归各自的滚动区裁。`false` 回到自己垫底。
    pub(crate) fn lay_over(&mut self, id: NodeId, over: bool) {
        self.lift(id, over);
        self.node_mut(id).laid_over = over;
        self.unsettle(id);
    }

    /// 滚动区 `id` 能自己清底的范围：只有这里能从它画起、整块挪像素。底下还露着别的（[`Node::laid_over`]）时没有；在圆角的
    /// 面板里时不进圆角弯着的那两截（[`Widget::straight_part`]），那里的底归面板垫，方的一块会把圆角盖掉。
    pub(super) fn own_ground(&self, id: NodeId) -> Rect {
        let mut area = self.widget(id).clip_area(self.bounds(id));
        let mut current = Some(id);
        while let Some(at) = current {
            if self.node(at).laid_over || self.is_flown_over(at) {
                return Rect::default();
            }
            if let Some(straight) = self.widget(at).straight_part(self.bounds(at)) {
                area = area.intersect(straight);
            }
            // 浮层单独画，不在它外面那些的底上。
            current = self.parent(at).filter(|_| self.layer(at).is_none());
        }
        area
    }

    /// 在退场的子树里（[`Self::set_inert`]）：悬停、按住、焦点都不该落在它上面。
    pub fn is_inert(&self, id: NodeId) -> bool {
        self.node(id).inert
    }

    /// 节点和子孙整块画多浓。变了的话它们的像素都变了，整棵子树重画；屏幕上只有 255 档，变不到一档的不算变
    /// （淡入淡出最后那一段走得很慢，每帧只差一点点）。
    pub fn fade(&mut self, id: NodeId, opacity: f32) {
        let opacity = (opacity * 255.0).round() / 255.0;
        if self.node(id).opacity == opacity {
            return;
        }
        self.node_mut(id).opacity = opacity;
        self.mark_all_dirty(id);
    }

    /// 节点和子孙上面 `cut` 这么高的一截不画：从抽屉口里滑出来的，还没出来的那一截看不见。裁在哪儿跟着节点挪。
    pub fn cut(&mut self, id: NodeId, cut: i32) {
        if self.node(id).cut == cut {
            return;
        }
        self.node_mut(id).cut = cut;
        self.mark_all_dirty(id);
    }

    /// 旁边没有浮着的面板（侧栏贴着边）时，里面横着滚过去的内容（[`Widget::clip_area`]）到它的边为止。
    pub(crate) fn confine(&mut self, id: NodeId, confined: bool) {
        if self.node(id).confined != confined {
            self.node_mut(id).confined = confined;
            self.unsettle(id);
        }
    }

    fn mark_all_dirty(&mut self, id: NodeId) {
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
                    Some(
                        Layer::Tip
                            | Layer::Above { .. }
                            | Layer::Carried { .. }
                            | Layer::Dialog { modal: false }
                    )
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

    /// 从 `id` 到它里面最深的、范围里有这一点的那一串：正在处理事件的控件问自己的子孙。
    pub(crate) fn hit_within(&self, id: NodeId, x: f64, y: f64) -> Vec<NodeId> {
        let mut path = Vec::new();
        self.hit_node(id, x, y, &mut path);
        path
    }

    fn hit_node(&self, id: NodeId, x: f64, y: f64, path: &mut Vec<NodeId>) -> bool {
        let node = self.node(id);
        let reached = node.bounds.contains(x, y) || self.slid_out_at(id, x, y);
        let reach = self.widget(id).pointer_reach();
        if node.inert || !reached || reach == PointerReach::Nothing {
            return false;
        }
        path.push(id);
        let inside = (self.paint_order(id).rev()).any(|child| self.hit_node(child, x, y, path));
        if !inside && reach == PointerReach::Content {
            path.pop();
            return false;
        }
        true
    }

    /// 这一点上露着的是 `id` 里滑到外面去的内容（[`Widget::clip_area`]）。
    fn slid_out_at(&self, id: NodeId, x: f64, y: f64) -> bool {
        self.slid_out
            .iter()
            .any(|(from, area)| area.contains(x, y) && self.is_within(*from, id))
    }

    /// 按树的顺序列出控件满足条件的节点。
    pub fn collect(&self, wanted: impl Fn(&dyn Widget<S>) -> bool) -> Vec<NodeId> {
        let mut found = Vec::new();
        if let Some(root) = self.root {
            self.collect_into(root, &wanted, &mut found);
        }
        found
    }

    /// 见 [`crate::Runtime::cut_outlines`]。
    pub(crate) fn cut_outlines(&self, scale: f32, theme: &crate::Theme) -> Vec<(Rect, Rect)> {
        let outlined = |id: &NodeId| {
            let bounds = self.bounds(*id);
            let widget = self.widget(*id);
            let ring = widget
                .hover_spot(bounds, scale, theme)
                .map_or(bounds, |spot| spot.rect);
            bounds
                .inset(-((widget.reach() * scale).ceil() as i32))
                .union(ring)
        };
        self.collect(|widget| widget.focusable())
            .into_iter()
            .filter_map(|id| {
                let (bounds, clip) = (self.bounds(id), self.node(id).clip);
                let cut = !bounds.is_empty()
                    && clip.contains_rect(bounds)
                    && !clip.contains_rect(outlined(&id));
                cut.then_some((bounds, clip))
            })
            .collect()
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
#[path = "tree_flights.rs"]
mod flights;
#[path = "tree_focus.rs"]
mod focus;

#[path = "tree_paint.rs"]
mod paint;

#[path = "tree_popups.rs"]
mod popups;

#[path = "tree_reconcile.rs"]
mod reconcile;

#[path = "tree_settled.rs"]
mod settled;

#[path = "tree_unfold.rs"]
mod unfold;

use bounds::Blit;
pub(crate) use flights::{Passing, Restyling, Takeover};
use settled::Standing;
