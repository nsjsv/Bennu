//! 窗口的悬停底（[`crate::glow`]）在运行时这一层的事：找侧栏选中的那一项、找指针下面要悬停底的控件、
//! 算重画的地方。

use super::{Common, Pane};
use crate::glow::Parking;
use crate::tree::Surface;
use crate::widget::Underglow;
use crate::App;

impl<A: App> Pane<A> {
    /// 重新描述以后找侧栏选中的那一项：选中换了一项、侧栏没了都跟着变。
    pub(super) fn find_glow_home(&mut self) {
        let tree = &self.tree;
        self.glow_home = tree
            .collect(|widget| widget.glow_parking() == Parking::Chosen)
            .into_iter()
            .find(|id| !tree.in_float(*id));
    }

    /// 指针在窗口上、不在弹出面和浮层（对话框、提示）上：悬停底只跟着这时的指针。
    pub(super) fn pointer_on_window(&self) -> bool {
        self.pointer_surface == Surface::Window
            && self
                .hovered
                .last()
                .is_some_and(|id| !self.tree.in_float(*id))
    }

    /// 排完版、画之前：告诉悬停底现在指针下面是谁、各控件在哪，变了的地方标上重画，交给画的时候用。
    pub(super) fn place_glow(&mut self, common: &mut Common<A>) {
        let (theme, scale) = (&common.shared.theme, common.shared.scale);
        let tree = &self.tree;
        let place = |id| {
            tree.contains(id)
                .then(|| tree.widget(id).hover_spot(tree.bounds(id), scale, theme))
                .flatten()
                .map(|spot| (spot, tree.clip(id)))
        };
        // 用键盘挪的焦点显着时垫在拿着焦点的控件上（它不要悬停底就回家）。不然跟着指针：指针在弹出面、浮层上时
        // 窗口里没有要它的控件；在窗口上时是最深的那个要它的。
        let hovered = match self.shown_focus() {
            Some(id) => (!tree.in_float(id) && place(id).is_some())
                .then(|| (id, tree.widget(id).glow_parking())),
            None => self
                .pointer_on_window()
                .then(|| {
                    self.hovered
                        .iter()
                        .rev()
                        .find(|id| place(**id).is_some())
                        .map(|id| (*id, tree.widget(*id).glow_parking()))
                })
                .flatten(),
        };
        // 开着菜单的控件一直被包着：菜单里的高光从它那里分出来、回到它那里（菜单在自己的面上画自己那一块）。
        let opener = tree
            .root_menus()
            .first()
            .and_then(|menu| tree.parent(*menu))
            .filter(|owner| !tree.in_float(*owner) && place(*owner).is_some());
        let hovered = opener
            .map(|owner| (owner, tree.widget(owner).glow_parking()))
            .or(hovered);
        let window = tree.window_rect();
        self.glow
            .aim(hovered, self.glow_home, &place, window, scale);
        let look = self.glow.look();
        let areas =
            |look: Option<crate::glow::Look>| look.map(|look| look.areas()).unwrap_or_default();
        if look != self.painted_glow {
            for area in areas(self.painted_glow).into_iter().chain(areas(look)) {
                self.tree.repaint_glow(area);
            }
        } else {
            // 垫在滚动区里的那部分被内容带着挪走了：它不跟着内容走，原地重画。
            for area in areas(look) {
                if self.tree.shifts_pixels_in(Surface::Window, area) {
                    self.tree.repaint_glow(area);
                }
            }
        }
        self.painted_glow = look;
        common.shared.window_glow = look;
        let panel = self.tree.floating_panel();
        common.shared.underglow = Underglow::Window(look.map(|look| match panel {
            Some(panel) => look.clipped(|clip| self.tree.beside_panel(panel, clip)),
            None => look,
        }));
    }
}

#[cfg(test)]
impl<A: App> super::Runtime<A> {
    /// 窗口的两块悬停底（侧栏那一块、跑出去的那一块）这一帧画在哪（取整到像素）。
    pub(crate) fn glow_rects(&self, window: tondo::WindowId) -> [Option<tondo::Rect>; 2] {
        self.pane(window)
            .painted_glow
            .map_or([None, None], |look| look.rects())
    }

    /// 开着的菜单里的高光画在哪（菜单自己的坐标）。
    pub(crate) fn menu_glow_rect(&self, window: tondo::WindowId) -> Option<tondo::Rect> {
        let tree = &self.pane(window).tree;
        tree.collect(|widget| widget.as_any().is::<crate::widgets::menu::MenuPanel<A>>())
            .into_iter()
            .find_map(|id| {
                tree.widget(id)
                    .as_any()
                    .downcast_ref::<crate::widgets::menu::MenuPanel<A>>()
                    .and_then(|panel| panel.glow_rect())
            })
    }

    /// 跑出去的那一块只画在哪里面。
    pub(crate) fn glow_clip(&self, window: tondo::WindowId) -> Option<tondo::Rect> {
        self.pane(window)
            .painted_glow
            .and_then(|look| look.roam_clip())
    }

    /// 跑出去的那一块是多宽的一圈；垫满是 `None`。
    pub(crate) fn glow_ring(&self, window: tondo::WindowId) -> Option<f32> {
        self.pane(window)
            .painted_glow
            .and_then(|look| look.roam_ring())
    }
}
