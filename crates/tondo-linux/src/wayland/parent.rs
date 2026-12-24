//! 父窗口（[`tondo::Window::parent`]）：同一程序的窗口用 `xdg_toplevel.set_parent`；别的程序导出的句柄经
//! xdg-foreign v2 导入、再把我们的窗口挂上去。合成器就把它放在父窗口上面、跟着父窗口。
//!
//! 模态（[`tondo::Window::modal`]）经 xdg-dialog-v1 告诉合成器；父窗口的输入由我们自己挡（协议说过滤父窗口的
//! 事件是程序自己的事），见 `Client::dispatch_input`。

use tondo::{InputEvent, Parent, WindowId};
use wayland_client::globals::GlobalList;
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols::xdg::dialog::v1::client::xdg_dialog_v1::{self, XdgDialogV1};
use wayland_protocols::xdg::dialog::v1::client::xdg_wm_dialog_v1::{self, XdgWmDialogV1};
use wayland_protocols::xdg::foreign::zv2::client::zxdg_imported_v2::{self, ZxdgImportedV2};
use wayland_protocols::xdg::foreign::zv2::client::zxdg_importer_v2::{self, ZxdgImporterV2};
use wayland_protocols::xdg::shell::client::xdg_toplevel::XdgToplevel;

use super::window::Client;
use crate::parent::{modal_blockers, own_parent};

pub(crate) fn bind_importer(
    globals: &GlobalList,
    queue: &QueueHandle<Client>,
) -> Option<ZxdgImporterV2> {
    globals.bind(queue, 1..=1, ()).ok()
}

pub(crate) fn bind_dialogs(
    globals: &GlobalList,
    queue: &QueueHandle<Client>,
) -> Option<XdgWmDialogV1> {
    globals.bind(queue, 1..=1, ()).ok()
}

/// 窗口现在挂着的父窗口。
#[derive(Default)]
pub(crate) struct ParentLink {
    /// 挂的是谁：和照应用报的算出来的比，不一样才重新挂。按父窗口的 xdg 对象认，父窗口收了又用同一个
    /// 编号开出来也认得出是新的。
    target: Option<Target>,
    /// 导入的别的程序的窗口：导入对象活着关系才在，换父窗口、收窗口时销毁。
    imported: Option<ZxdgImportedV2>,
    /// 告诉合成器它是对话框的那个对象（一个窗口只能建一个，头一回要模态时建）和现在是不是模态。
    dialog: Option<(XdgDialogV1, bool)>,
    /// 被哪个模态窗口挡着：这时指针、按键不交给应用，按下时把那个窗口提到前面。
    pub(crate) blocked_by: Option<WindowId>,
}

#[derive(Clone, PartialEq)]
enum Target {
    Window(XdgToplevel),
    Foreign(String),
}

impl Drop for ParentLink {
    fn drop(&mut self) {
        if let Some(imported) = self.imported.take() {
            imported.destroy();
        }
        if let Some((dialog, _)) = self.dialog.take() {
            dialog.destroy();
        }
    }
}

impl Client {
    /// 各窗口照应用报的挂上父窗口；父窗口没开着、句柄是 X 的、合成器不能导入别的程序的窗口时不挂。
    /// 建完、收完窗口以后调：父窗口可能排在后面才建，收了的父窗口也要从孩子身上摘掉。
    pub(crate) fn sync_parents(&mut self) {
        for index in 0..self.windows.len() {
            let wanted = self.parent_target(index);
            let top = &mut self.windows[index];
            if top.parent.target == wanted {
                continue;
            }
            if let Some(imported) = top.parent.imported.take() {
                imported.destroy();
            }
            match (&wanted, &self.importer) {
                (Some(Target::Window(parent)), _) => {
                    top.window.xdg_toplevel().set_parent(Some(parent));
                }
                (Some(Target::Foreign(handle)), Some(importer)) => {
                    let imported = importer.import_toplevel(handle.clone(), &self.queue, ());
                    imported.set_parent_of(top.surface());
                    top.parent.imported = Some(imported);
                }
                _ => top.window.xdg_toplevel().set_parent(None),
            }
            top.parent.target = wanted;
        }
        self.sync_modal();
    }

    /// 模态的告诉合成器；各窗口被谁挡着跟上，刚被挡住、指针还在上面的当指针离开了（悬停的不再亮着）。
    fn sync_modal(&mut self) {
        let windows = &mut self.windows;
        for top in windows.iter_mut() {
            let modal = top.spec.modal;
            if let Some((dialog, shown)) = &mut top.parent.dialog {
                if *shown != modal {
                    match modal {
                        true => dialog.set_modal(),
                        false => dialog.unset_modal(),
                    }
                    *shown = modal;
                }
            } else if let (true, Some(dialogs)) = (modal, &self.dialogs) {
                let dialog = dialogs.get_xdg_dialog(top.window.xdg_toplevel(), &self.queue, ());
                dialog.set_modal();
                top.parent.dialog = Some((dialog, true));
            }
        }
        let blockers = modal_blockers(windows.len(), |at| &windows[at].spec);
        for (index, blocker) in blockers.into_iter().enumerate() {
            let blocked_by = blocker.map(|modal| self.windows[modal].id);
            let top = &mut self.windows[index];
            let newly = blocked_by.is_some() && top.parent.blocked_by.is_none();
            top.parent.blocked_by = blocked_by;
            if newly && self.pointer_window == Some(top.id) {
                let window = top.id;
                self.dispatch_input(window, InputEvent::PointerLeft);
            }
        }
    }

    /// 窗口 `index` 被模态窗口挡着时，这件事交不交给应用；不交的按下把挡着的那个提到前面。
    pub(crate) fn let_through(&self, index: usize, event: &InputEvent) -> bool {
        let Some(modal) = self.windows[index].parent.blocked_by else {
            return true;
        };
        if crate::parent::reaches_blocked_window(event) {
            return true;
        }
        if let (InputEvent::PointerPressed { .. }, Some(modal)) = (event, self.index_of(modal)) {
            self.activate(self.windows[modal].surface(), None);
        }
        false
    }

    fn parent_target(&self, index: usize) -> Option<Target> {
        let windows = &self.windows;
        match windows[index].spec.parent.as_ref()? {
            Parent::Window(_) => {
                let parent = own_parent(windows.len(), |at| &windows[at].spec, index)?;
                Some(Target::Window(
                    windows[parent].window.xdg_toplevel().clone(),
                ))
            }
            Parent::Wayland(handle) => self
                .importer
                .is_some()
                .then(|| Target::Foreign(handle.clone())),
            Parent::X11(_) => None,
        }
    }
}

impl Dispatch<XdgWmDialogV1, ()> for Client {
    fn event(
        _: &mut Self,
        _: &XdgWmDialogV1,
        _: xdg_wm_dialog_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<XdgDialogV1, ()> for Client {
    fn event(
        _: &mut Self,
        _: &XdgDialogV1,
        _: xdg_dialog_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZxdgImporterV2, ()> for Client {
    fn event(
        _: &mut Self,
        _: &ZxdgImporterV2,
        _: zxdg_importer_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZxdgImportedV2, ()> for Client {
    fn event(
        _: &mut Self,
        _: &ZxdgImportedV2,
        _: zxdg_imported_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // 句柄失效了（对方窗口关了）：合成器自己解除关系，窗口照常当独立的。
    }
}
