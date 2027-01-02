//! 排版时控件拿到的上下文。

use tondo::{Image, Rect, SpringParams, TextSystem};

use crate::element::{Element, Key};
use crate::glow::Spot;
use crate::theme::Theme;
use crate::tree::{NodeId, Passing, Restyling, Takeover, Tree};
use crate::units::{Constraints, Extent, Frame};

use super::{Departure, Layer, Morphing, Shared, Slot};

/// 排版时控件拿到的：量子控件、摆子控件、取字体和主题。
pub struct LayoutCx<'a, S: 'static> {
    pub(crate) tree: &'a mut Tree<S>,
    pub(crate) node: NodeId,
    pub(crate) shared: &'a mut Shared,
    pub(crate) app: &'a S,
}

impl<'a, S: 'static> LayoutCx<'a, S> {
    pub fn scale(&self) -> f32 {
        self.shared.scale
    }

    pub fn theme(&self) -> &Theme {
        &self.shared.theme
    }

    pub fn text(&mut self) -> &mut TextSystem {
        &mut self.shared.text
    }

    /// 应用的状态。借的是排这一遍的整个过程：拿着它照样能排字（[`LayoutCx::text`]），按应用里的数据排版的控件
    /// （按需读的大文档）不用先拷一份。
    pub fn app(&self) -> &'a S {
        self.app
    }

    /// 逻辑像素换成物理像素。
    pub fn px(&self, logical: f32) -> f32 {
        logical * self.shared.scale
    }

    /// 拖进窗口里来的东西是谁拖的；没有拖着东西进来是 `None`。拖着东西进来、走了框架都整窗重排一遍：要跟着
    /// 变样子的（侧栏空着的那组露出小标题当落点）排版时看它。
    pub fn incoming_drag(&self) -> Option<tondo::DragOrigin> {
        self.shared.incoming_drag
    }

    /// 要排的子控件（不含浮层：浮层框架自己排）。
    pub fn children(&self) -> Vec<NodeId> {
        self.tree
            .children(self.node)
            .iter()
            .copied()
            .filter(|child| self.tree.widget(*child).layer().is_none())
            .collect()
    }

    /// 挂着的浮层（菜单、提示）换成 `float`：开着、换了（换了种类、key 是新的一个）、收起（`None`）。
    /// 只挂一个；自己排的子控件原样留着。返回挂着的那个。
    pub fn set_float(&mut self, float: Option<Element<S>>) -> Option<NodeId> {
        match (float, self.float()) {
            (Some(float), Some(child)) => {
                self.update_child(child, float);
            }
            (float, existing) if float.is_some() || existing.is_some() => {
                let mut slots: Vec<Slot<S>> = self.children().into_iter().map(Slot::Keep).collect();
                slots.extend(float.map(Slot::New));
                self.set_children(slots);
            }
            _ => {}
        }
        self.float()
    }

    /// `child` 里面有菜单开着（刚量过它，开关菜单都要重排）。
    pub(crate) fn holds_menu(&self, child: NodeId) -> bool {
        matches!(self.tree.widget(child).layer(), Some(Layer::Menu(_)))
            || self
                .tree
                .children(child)
                .iter()
                .any(|child| self.holds_menu(*child))
    }

    /// 挂着的浮层（[`Self::set_float`]）。
    pub(crate) fn float(&self) -> Option<NodeId> {
        self.tree
            .children(self.node)
            .iter()
            .copied()
            .find(|child| self.tree.widget(*child).layer().is_some())
    }

    pub fn frame_of(&self, child: NodeId) -> Frame {
        self.tree.frame(child)
    }

    /// 量一个子控件：它在 `constraints` 里要多大（它的子控件也一并排好）。
    pub fn measure(&mut self, child: NodeId, constraints: Constraints) -> Extent {
        self.tree
            .layout_node(child, constraints, self.shared, self.app)
    }

    /// 只排了露出来的那些：排完以后每次都来问露着的是哪一截（[`Widget::unfold`]）。
    pub(crate) fn unfold_in_sight(&mut self) {
        self.tree.unfold_in_sight(self.node);
    }

    /// 把子控件放在离自己左上角 `(x, y)` 的地方（物理像素）。
    pub fn place(&mut self, child: NodeId, x: f32, y: f32) {
        self.tree.place(child, x, y);
    }

    /// 标签是 `tag` 的 [`crate::morph`] 上一次排版画在哪（窗口里的物理像素），它从那里飞过来；那时不在的没有。
    pub(crate) fn morphed_from(&mut self, tag: Key) -> Option<Departure> {
        self.tree.morphed_from(tag)
    }

    /// 大的要从小的那份（标签是 `home`）长大：小的上一次排版画在哪（[`Tree::pick_up`]）。
    pub(crate) fn pick_up(&mut self, home: Key, pace: SpringParams) -> Option<Departure> {
        self.tree.pick_up(home, pace)
    }

    /// `child` 里标了 [`crate::morph`] 的那一块，现在画在哪。
    pub(crate) fn morph_inside(&self, child: NodeId) -> Option<(Morphing, Rect)> {
        self.tree.morph_inside(child)
    }

    /// `child` 里画着的那张图。
    pub(crate) fn picture_inside(&self, child: NodeId) -> Option<Image> {
        self.tree.picture_inside(child)
    }

    /// 换走的 `leaving` 里的大图，小的那份（标签是 `home`）从那里飞回自己的地方（[`Tree::send_home`]）。
    pub(crate) fn send_home(&mut self, home: Key, leaving: NodeId, pace: SpringParams) {
        self.tree.send_home(home, leaving, pace);
    }

    /// 正在排换了样子的内容（[`LayoutCx::restyling`]）：这一次才排出来的东西要有个来处，飞过来、滑出来或者淡入。
    pub(crate) fn is_restyling(&self) -> bool {
        !matches!(self.tree.restyling(), Restyling::No)
    }

    /// 正在排的是一整份新的，接着换走的那一份（[`LayoutCx::taking_over`]）。
    pub(crate) fn takes_over(&self) -> Option<Takeover> {
        match self.tree.restyling() {
            Restyling::After(before) => Some(before.clone()),
            Restyling::No | Restyling::Yes => None,
        }
    }

    /// 排 `layout` 里的子控件；`restyled` 是它们换了样子（列表↔网格、整块换成另一种控件）：里面的
    /// [`crate::morph`] 从上次画的地方飞过来，上次没有的淡入。别的时候（滚动、换排序、拖宽）一直在的跟着就变，不飞。
    pub(crate) fn restyling<R>(
        &mut self,
        restyled: bool,
        layout: impl FnOnce(&mut Self) -> R,
    ) -> R {
        if !restyled {
            return layout(self);
        }
        let outer = self.tree.set_restyling(Restyling::Yes);
        let laid_out = layout(self);
        self.tree.set_restyling(outer);
        laid_out
    }

    /// 排 `layout` 里的子控件，只是路上的一帧，下一帧又是别的大小：图缩得快就行，落下以后再缩清楚；多大不算数，不去告诉应用。
    /// 来的地方画着 `picture`。
    pub(crate) fn in_passing<R>(
        &mut self,
        picture: Option<Image>,
        layout: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let outer = self.tree.set_passing(Some(Passing { picture }));
        let laid_out = layout(self);
        self.tree.set_passing(outer);
        laid_out
    }

    /// 正在排的只是路上的一帧（[`LayoutCx::in_passing`]）。
    pub(crate) fn is_in_passing(&self) -> bool {
        self.tree.passing().is_some()
    }

    /// 路上来的地方画着的图。
    pub(crate) fn picture_left(&self) -> Option<&Image> {
        self.tree.passing()?.picture.as_ref()
    }

    /// 排 `layout` 里的子控件：换来的一整份新的，里面的 [`crate::morph`] 接着 `before` 长大。
    pub(crate) fn taking_over<R>(
        &mut self,
        before: Takeover,
        layout: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let outer = self.tree.set_restyling(Restyling::After(before));
        let laid_out = layout(self);
        self.tree.set_restyling(outer);
        laid_out
    }

    /// 换走的 `child` 停在现在的样子（[`Tree::freeze`]）。
    pub(crate) fn freeze(&mut self, child: NodeId) {
        self.tree.freeze(child);
    }

    /// 换走的 `child` 留在窗口里现在的地方（[`Tree::leave_in_place`]），不用再摆它。
    pub(crate) fn leave_in_place(&mut self, child: NodeId) {
        self.tree.leave_in_place(child);
    }

    /// 换来的 `child` 画在正在淡掉的旧内容上面，旧的从空处露出来（[`Tree::lay_over`]）；`false` 是旧的淡完了。
    pub(crate) fn lay_over(&mut self, child: NodeId, over: bool) {
        self.tree.lay_over(child, over);
    }

    /// 换走的 `child` 里飞到新内容里去了的不再画（[`Tree::hide_flown`]）。
    pub(crate) fn hide_flown(&mut self, child: NodeId) {
        self.tree.hide_flown(child);
    }

    /// 子控件（连同它的子孙）整块画多浓：1 照常，0 不画，中间的整块淡下去（淡入淡出）。
    pub fn fade(&mut self, child: NodeId, opacity: f32) {
        self.tree.fade(child, opacity);
    }

    /// 子控件（连同子孙）上面 `cut` 物理像素高的一截不画（[`Tree::cut`]）；0 是整个都画。
    pub fn cut(&mut self, child: NodeId, cut: i32) {
        self.tree.cut(child, cut);
    }

    /// 子控件正在路上，离最后的地方还差 `detour`（物理像素，[`Tree::detour`]）。
    pub(crate) fn detour(&mut self, child: NodeId, detour: (i32, i32)) {
        self.tree.detour(child, detour);
    }

    /// 子控件抬起来，画在别的子控件上面（拖着换位置的那一行从别的行上面滑过去）；`false` 放回描述里
    /// 的顺序。
    pub fn lift(&mut self, child: NodeId, lifted: bool) {
        self.tree.lift(child, lifted);
    }

    /// 子控件里横着滚过去的内容到它的边为止，不滑到外面去（[`Widget::clip_area`]）。
    pub(crate) fn confine(&mut self, child: NodeId, confined: bool) {
        self.tree.confine(child, confined);
    }

    /// 子控件（连同子孙）在退场：照常排、画，但点不到、Tab 不到、读屏不念，拿着的焦点交出来。应用已经
    /// 不再描述它（收起的内容、换走的页），里面的回调是旧的。`false` 回到能用（半路又展开了）。
    pub fn inert(&mut self, child: NodeId, inert: bool) {
        self.tree.set_inert(child, inert);
    }

    /// 给子控件换上新描述，像重新生成描述时一样对上新旧：同一种、同一个 key 只动变了的，否则换成
    /// 新的一个。返回现在的子控件。
    pub fn update_child(&mut self, child: NodeId, element: Element<S>) -> NodeId {
        self.tree.update(child, element, self.app)
    }

    /// 自己管子控件的（列表滚动）：子控件换成这一串，没留下的删掉。
    pub fn set_children(&mut self, slots: Vec<Slot<S>>) {
        self.tree.set_children(self.node, slots, self.app);
    }

    /// 弹出面（菜单）用：合成器摆好它了没有。
    pub(crate) fn popup_placed(&self) -> bool {
        self.tree.popup_placed(self.node)
    }

    /// 弹出面（菜单）用：开它的控件被悬停底包着的样子，在菜单自己的坐标里（[`Tree::opener_spot`]）。
    pub(crate) fn opener_spot(&self) -> Option<Spot> {
        self.tree.opener_spot(self.node, &self.shared.theme)
    }

    /// 弹出面（菜单）用：开它的控件所在的面上的一块换到菜单自己的坐标里（[`Tree::menu_local`]）。
    pub(crate) fn menu_local(&self, rect: Rect) -> Option<Rect> {
        self.tree.menu_local(self.node, rect)
    }

    /// 排版时才定下、要动起来的（按排出来的位置对上的果冻块、滚过去以后换了条目的悬停块）：
    /// 从下一帧起推 [`Widget::animate`]。推动画在排版之前，排版里才开始的动画不说就没人推。
    pub fn animate(&mut self) {
        self.tree.start_animating(self.node);
    }
}
