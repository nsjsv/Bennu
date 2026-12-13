//! Wayland 这边的读屏：适配器交回来的事交给应用，读得出的变了给新树（共用的部分见 [`crate::access`]）。

use crate::access::AccessEvent;

use super::window::Client;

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

    /// 读屏软件连着的窗口里，读得出的变了就给新树（画完一帧以后：排版、重新描述都在画里）。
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
}
