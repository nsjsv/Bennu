//! X11 这边的读屏：适配器交回来的事交给应用，读得出的变了给新树，窗口挪了告诉适配器它在屏幕上的哪
//! （共用的部分见 [`crate::access`]）。

use tondo::accesskit::Rect;
use x11rb::protocol::xproto::ConnectionExt as _;

use super::client::Client;
use crate::access::AccessEvent;

impl Client {
    /// 适配器交回来的一件事。窗口已经收掉的不管（它的适配器跟着没了）。
    pub(crate) fn access_event(&mut self, event: AccessEvent) {
        match event {
            AccessEvent::Activated(window) => {
                let Some(index) = self.index_of(window) else {
                    return;
                };
                let tree = self.app.accessibility_tree(window);
                let top = &mut self.windows[index];
                top.access_active = true;
                top.access.update_if_active(|| tree);
                self.window_moved(index);
            }
            AccessEvent::Deactivated(window) => {
                if let Some(index) = self.index_of(window) {
                    self.windows[index].access_active = false;
                }
            }
            AccessEvent::Action(window, request) => {
                if self.index_of(window).is_some() {
                    self.app.accessibility_action(window, request);
                    self.after_event();
                }
            }
        }
    }

    /// 读屏软件连着的窗口里，读得出的变了就给新树（画完以后：排版、重新描述都在画里）。
    pub(crate) fn sync_accessibility(&mut self) {
        for index in 0..self.windows.len() {
            if !self.windows[index].access_active {
                continue;
            }
            let window = self.windows[index].id;
            if let Some(update) = self.app.accessibility_update(window) {
                self.windows[index].access.update_if_active(|| update);
            }
        }
    }

    /// 窗口挪了、改了大小：读屏软件连着时告诉它窗口在屏幕上的哪（放大镜、指着念要用）。
    pub(crate) fn window_moved(&mut self, index: usize) {
        let top = &self.windows[index];
        if !top.access_active {
            return;
        }
        let Some(origin) = self
            .conn
            .translate_coordinates(top.xid, self.root, 0, 0)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
        else {
            return;
        };
        let (width, height) = top.size();
        // 读屏软件要的是内容的位置，内容在外框里面。
        let margin = f64::from(top.frame.margin);
        let (x, y) = (
            f64::from(origin.dst_x) + margin,
            f64::from(origin.dst_y) + margin,
        );
        let bounds = Rect {
            x0: x,
            y0: y,
            x1: x + f64::from(width),
            y1: y + f64::from(height),
        };
        self.windows[index]
            .access
            .set_root_window_bounds(bounds, bounds);
    }
}
