//! 读屏软件（经 AT-SPI，Wayland、X11 一样）：每个窗口一个 AccessKit 适配器。读屏软件没连时适配器只在
//! 后台线程里等着，一点树都不建；连上了要树、要做事，都从后台线程经通道交回事件循环，在界面线程上
//! 向应用要。

use calloop::channel::Sender;
use tondo::accesskit::{
    ActionHandler, ActionRequest, ActivationHandler, DeactivationHandler, TreeUpdate,
};
use tondo::WindowId;

/// 适配器从后台线程交回来的。
pub(crate) enum AccessEvent {
    /// 读屏软件连上了，要这个窗口的整棵树。
    Activated(WindowId),
    Deactivated(WindowId),
    Action(WindowId, ActionRequest),
}

/// 窗口 `window` 的适配器。
pub(crate) fn adapter(window: WindowId, events: Sender<AccessEvent>) -> accesskit_unix::Adapter {
    let handler = || Relay {
        window,
        events: events.clone(),
    };
    accesskit_unix::Adapter::new(handler(), handler(), handler())
}

/// 把适配器在后台线程上收到的转给事件循环。
struct Relay {
    window: WindowId,
    events: Sender<AccessEvent>,
}

impl ActivationHandler for Relay {
    /// 树只能在界面线程上建：这里先不给，事件循环收到以后马上给（适配器认这样）。
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        let _ = self.events.send(AccessEvent::Activated(self.window));
        None
    }
}

impl ActionHandler for Relay {
    fn do_action(&mut self, request: ActionRequest) {
        let _ = self.events.send(AccessEvent::Action(self.window, request));
    }
}

impl DeactivationHandler for Relay {
    fn deactivate_accessibility(&mut self) {
        let _ = self.events.send(AccessEvent::Deactivated(self.window));
    }
}
