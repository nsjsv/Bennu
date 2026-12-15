//! 弹出的菜单：开着的是哪些、合成器把它们摆在哪、按多大缩放画；拿掉的菜单先留着淡出，有新的
//! 菜单要开时马上收掉（抓着输入的弹出面只能叠在最上面一块上、只能从最上面一块收）。

use tondo::Rect;

use super::{NodeId, PopupPlacement, Surface, Tree};
use crate::glow::Spot;
use crate::theme::Theme;
use crate::widget::Layer;

impl<S: 'static> Tree<S> {
    pub fn popups(&self) -> &[PopupPlacement] {
        &self.popups
    }

    pub fn set_popup_origin(&mut self, float: NodeId, origin: (i32, i32)) {
        if self.stored(float) && self.node(float).popup_origin != Some(origin) {
            self.node_mut(float).popup_origin = Some(origin);
            // 菜单知道了自己摆在哪：重排一次，它的高光才能从开它的控件那里分出来（见 [`Self::opener_spot`]）。
            if self.contains(float) {
                self.mark_layout(float);
            }
        }
    }

    /// 合成器已经摆好了弹出面 `float`。
    pub(crate) fn popup_placed(&self, float: NodeId) -> bool {
        self.node(float).popup_origin.is_some()
    }

    /// 开弹出面 `float` 的控件被悬停底包着的样子，换到弹出面自己的坐标里（菜单的高光从它分出来、回到它那里）。
    /// 还没摆好、开它的控件不要悬停底、两块面的缩放不一样（在两块屏上）时没有。
    pub(crate) fn opener_spot(&self, float: NodeId, theme: &Theme) -> Option<Spot> {
        let owner = self.parent(float)?;
        let scale = self.surface_scale(self.surface(owner));
        let spot = self
            .widget(owner)
            .hover_spot(self.bounds(owner), scale, theme)?;
        Some(Spot {
            rect: self.menu_local(float, spot.rect)?,
            ..spot
        })
    }

    /// 开弹出面 `float` 的控件所在的面上的一块，换到菜单本身那一块（四周画影子的那一圈不算）左上角起的坐标里：
    /// 合成器说的位置就是这个角。还没摆好、两块面的缩放不一样（在两块屏上）时没有。
    pub(crate) fn menu_local(&self, float: NodeId, rect: Rect) -> Option<Rect> {
        let owner = self.parent(float)?;
        let (x, y) = self.node(float).popup_origin?;
        if self.surface_scale(self.surface(owner)) != self.surface_scale(Surface::Popup(float)) {
            return None;
        }
        Some(rect.translate(-x, -y))
    }

    /// 节点开着的弹出菜单，合成器摆好以后在节点所在的面上占的那块（按节点所在的面的缩放）。
    pub fn popup_area(&self, id: NodeId) -> Option<Rect> {
        let float = self
            .children(id)
            .iter()
            .copied()
            .find(|child| matches!(self.layer(*child), Some(Layer::Menu(_))))?;
        let (x, y) = self.node(float).popup_origin?;
        let bounds = self.bounds(float);
        let ratio =
            self.surface_scale(self.surface(id)) / self.surface_scale(Surface::Popup(float));
        let convert = |length: i32| (length as f32 * ratio).round() as i32;
        Some(Rect::new(
            x,
            y,
            convert(bounds.width),
            convert(bounds.height),
        ))
    }

    /// 合成器说弹出面 `float` 要按 `scale` 画：它和里面的整块重排。
    pub fn set_popup_scale(&mut self, float: NodeId, scale: f32) {
        if !self.contains(float) {
            return;
        }
        // 每块菜单出来时合成器都会说一次，多半和现在一样：一样就不重排。
        let drawn = self.surface_scale(Surface::Popup(float));
        self.node_mut(float).popup_scale = Some(scale);
        if drawn != scale {
            // 先往上标（碰到标过的就停），再把整块标上。
            self.mark_layout(float);
            self.invalidate_subtree_layout(float);
        }
    }

    fn invalidate_subtree_layout(&mut self, id: NodeId) {
        let node = self.node_mut(id);
        node.needs_layout = true;
        node.measured = None;
        for child in self.node(id).children.clone() {
            self.invalidate_subtree_layout(child);
        }
    }

    /// 面按多大的缩放画：窗口的，或弹出面排版时定下的。
    pub fn surface_scale(&self, surface: Surface) -> f32 {
        match surface {
            Surface::Window => self.window_scale,
            Surface::Popup(float) => self
                .popups
                .iter()
                .find(|popup| popup.float == float)
                .map_or(self.window_scale, |popup| popup.scale),
        }
    }

    /// 最上面那个开着的菜单（最里层的子菜单）。
    pub fn open_menu(&self) -> Option<NodeId> {
        self.popups
            .iter()
            .rev()
            .map(|popup| popup.float)
            .find(|id| self.contains(*id))
    }

    /// 开着的最外层菜单（锚点在窗口上的）。
    pub fn root_menus(&self) -> Vec<NodeId> {
        self.popups
            .iter()
            .filter(|popup| popup.parent == Surface::Window && self.contains(popup.float))
            .map(|popup| popup.float)
            .collect()
    }

    /// 菜单拿掉时整块（连同它开着的子菜单）留在原来的面上推收起的动画：不再挂在树上，不收事件、
    /// 不排版，动画停了再拿掉。点完一项、在外面点一下、指针离开，菜单都是淡出去，不是一下没了。
    pub(super) fn begin_closing(&mut self, id: NodeId) {
        self.node_mut(id).parent = None;
        self.closing.push(id);
        self.mark_closing(id);
    }

    fn mark_closing(&mut self, id: NodeId) {
        let node = self.node_mut(id);
        node.closing = true;
        node.widget.as_mut().expect("控件在").animate_out();
        self.start_animating(id);
        for child in self.node(id).children.clone() {
            self.mark_closing(child);
        }
    }

    /// 收起的动画推完了：整块连同子菜单从存储里拿走，平台跟着收掉它们的面。
    pub(super) fn finish_closing(&mut self, id: NodeId) {
        self.closing.retain(|closing| *closing != id);
        self.drop_subtree(id);
        self.forget_dropped_popups();
    }

    /// 收起中的菜单留在原来的位置，叠在开着的上面。这一帧开了新的菜单就先把它们全收掉：抓着输入
    /// 的弹出面只能叠在最上面一块上，也只能从最上面一块收。
    pub(super) fn keep_closing_popups(&mut self, previous: Vec<PopupPlacement>) {
        let opened = self
            .popups
            .iter()
            .any(|popup| !previous.iter().any(|before| before.float == popup.float));
        if opened {
            return self.finish_all_closing();
        }
        let closing: Vec<PopupPlacement> = previous
            .into_iter()
            .filter(|popup| self.stored(popup.float) && self.node(popup.float).closing)
            .collect();
        self.popups.extend(closing);
    }

    /// 收起中的菜单马上全部拿掉：有新的菜单要开（抓着输入的弹出面只能叠在最上面一块上，收起中
    /// 的不让开）。
    pub(super) fn finish_all_closing(&mut self) {
        for id in std::mem::take(&mut self.closing) {
            self.drop_subtree(id);
        }
        self.forget_dropped_popups();
    }

    fn forget_dropped_popups(&mut self) {
        let popups = std::mem::take(&mut self.popups);
        self.popups = popups
            .into_iter()
            .filter(|popup| self.stored(popup.float))
            .collect();
    }
}
