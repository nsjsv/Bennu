//! 不让屏幕变黑（[`tondo::Window::keep_awake`]）：合成器有 idle-inhibit 就在窗口的表面上挂一个（窗口看得见时管用，
//! 正合看视频），没有就经 D-Bus 找门户（[`crate::inhibit`]）。

use wayland_client::globals::GlobalList;
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols::wp::idle_inhibit::zv1::client::zwp_idle_inhibit_manager_v1::{
    self, ZwpIdleInhibitManagerV1,
};
use wayland_protocols::wp::idle_inhibit::zv1::client::zwp_idle_inhibitor_v1::{
    self, ZwpIdleInhibitorV1,
};

use super::window::Client;
use crate::inhibit::BusInhibit;

pub(crate) fn bind_idle_inhibit(
    globals: &GlobalList,
    queue: &QueueHandle<Client>,
) -> Option<ZwpIdleInhibitManagerV1> {
    globals.bind(queue, 1..=1, ()).ok()
}

/// 拿着的「别黑屏」，收掉就撤销。
pub(crate) enum KeepAwake {
    Surface(ZwpIdleInhibitorV1),
    Bus { _held: BusInhibit },
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        if let Self::Surface(inhibitor) = self {
            inhibitor.destroy();
        }
    }
}

impl Client {
    /// 窗口 `index` 照应用说的拿着、撤销「别黑屏」。
    pub(crate) fn sync_keep_awake(&mut self, index: usize) {
        let top = &self.windows[index];
        let wanted = top.spec.keep_awake.as_deref();
        let awake = match (wanted, top.awake.is_some()) {
            (Some(reason), false) => match &self.idle_inhibit {
                Some(manager) => Some(KeepAwake::Surface(manager.create_inhibitor(
                    top.surface(),
                    &self.queue,
                    (),
                ))),
                None => BusInhibit::start(&self.bus, &self.app_id, reason)
                    .map(|held| KeepAwake::Bus { _held: held }),
            },
            (None, true) => None,
            _ => return,
        };
        self.windows[index].awake = awake;
    }
}

impl Dispatch<ZwpIdleInhibitManagerV1, ()> for Client {
    fn event(
        _: &mut Self,
        _: &ZwpIdleInhibitManagerV1,
        _: zwp_idle_inhibit_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwpIdleInhibitorV1, ()> for Client {
    fn event(
        _: &mut Self,
        _: &ZwpIdleInhibitorV1,
        _: zwp_idle_inhibitor_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
