//! 弹出菜单在运行时这一层的事：Esc、在外面按一下收起菜单，列出开着的弹出面交给平台，画弹出面。

use std::time::Instant;

use tondo::{Backdrop, Damage, PaintTarget};

use super::{Common, Pane, MENU_GAP};
use crate::tree::{NodeId, Surface};
use crate::widget::Event;
use crate::App;

impl<A: App> Pane<A> {
    /// 收起最里层那个菜单（Esc）：交给开着它的控件。返回有没有开着的菜单。
    pub(super) fn close_top_menu(&mut self, common: &mut Common<A>, now: Instant) -> bool {
        let Some(menu) = self.tree.open_menu() else {
            return false;
        };
        if let Some(owner) = self.tree.parent(menu) {
            self.send(common, owner, &Event::Dismiss, now);
        }
        true
    }

    /// 在窗口里挂着的下拉（[`crate::widget::Layer::Dropdown`]）和挂着它的控件外面按了指针（`path` 是按到的那一串）：
    /// 交给挂着它的控件收起。按在挂着它的控件上（弹出列表的圆钮、打着字的输入框）不算外面：那里自己定开关，
    /// 不然按圆钮收起时先被收起、松开时圆钮又把它打开。
    pub(super) fn dismiss_dropdowns_outside(
        &mut self,
        common: &mut Common<A>,
        path: &[NodeId],
        now: Instant,
    ) {
        let dropdowns = self
            .tree
            .collect(|widget| widget.layer() == Some(crate::widget::Layer::Dropdown));
        for dropdown in dropdowns {
            if let Some(owner) = self.tree.parent(dropdown).filter(|owner| !path.contains(owner)) {
                self.send(common, owner, &Event::Dismiss, now);
            }
        }
    }

    /// 收起所有菜单：交给开着最外层菜单的控件，子菜单跟着没了。返回有没有开着的菜单。
    pub(super) fn close_menus(&mut self, common: &mut Common<A>, now: Instant) -> bool {
        let roots = self.tree.root_menus();
        for menu in &roots {
            if let Some(owner) = self.tree.parent(*menu) {
                self.send(common, owner, &Event::Dismiss, now);
            }
        }
        !roots.is_empty()
    }

    /// 现在开着的弹出面，交给平台的样子（[`tondo::Application::popups`]）。平台的缩放是屏幕的，不含应用的
    /// 放大 `zoom`；`radius` 是菜单的圆角（逻辑像素）。
    ///
    /// 合成器的模糊只能开、关，不能跟着菜单淡：整块都出来了才要，淡掉一点就不要了。换的时候菜单的底是实的，看不出来。
    pub(super) fn popup_list(&self, zoom: f32, radius: f32) -> Vec<tondo::Popup> {
        let blurs = self.backdrop.shown(self.window_state) == Backdrop::Blurred;
        self.tree
            .popups()
            .iter()
            .map(|popup| {
                let gap = (MENU_GAP * self.tree.surface_scale(popup.parent)).round() as i32;
                tondo::Popup {
                    id: popup.float.to_bits(),
                    parent: match popup.parent {
                        Surface::Window => None,
                        Surface::Popup(float) => Some(float.to_bits()),
                    },
                    anchor: popup.anchor,
                    side: popup.side,
                    // 往下弹的离锚点空一点；子菜单往上挪菜单的内边距，第一项和那一行对齐。
                    offset: match popup.side {
                        tondo::PopupSide::Below => (0, gap),
                        tondo::PopupSide::Beside => (0, -gap),
                    },
                    size: popup.size,
                    body: popup.body,
                    radius: radius * popup.scale,
                    scale: f64::from(popup.scale / zoom),
                    closing: !self.tree.contains(popup.float),
                    blur_behind: blurs && self.tree.widget(popup.float).is_fully_out(),
                }
            })
            .collect()
    }

    /// 画弹出面 `id`（[`tondo::Application::paint_popup`]）：新的、换了大小的整面画，别的只画变了的。
    pub(super) fn paint_popup_surface(
        &mut self,
        common: &mut Common<A>,
        id: u64,
        canvas: &mut dyn PaintTarget,
        damage: &mut Damage,
    ) {
        let float = NodeId::from_bits(id);
        if !self.tree.popups().iter().any(|popup| popup.float == float) {
            return;
        }
        let surface = Surface::Popup(float);
        let bounds = canvas.bounds();
        let unpainted = !self.painted_popups.contains(&float);
        if unpainted {
            self.painted_popups.push(float);
        }
        // 没画过的、画布是新的（刚建、换了大小或缩放、换了画法）整面画，攒着的变化没用。
        if unpainted || canvas.fresh() {
            self.tree.mark_painted(surface);
            self.tree.paint_popup(
                float,
                &mut canvas.painting().region(bounds),
                &mut common.shared,
            );
            damage.add(bounds);
            return;
        }
        let repaint = self.tree.take_damage(surface, canvas);
        if repaint.changed.is_empty() {
            return;
        }
        let mut painting = canvas.painting();
        for region in repaint.regions.rects() {
            self.tree
                .paint_popup(float, &mut painting.region(*region), &mut common.shared);
        }
        drop(painting);
        damage.extend(&repaint.changed);
    }
}
