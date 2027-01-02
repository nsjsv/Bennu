//! 用 Tondo 画的窗口（设置、属性、选择图标、LocalSend、发送到手机）：在同一个界面线程上跑、自己连 Wayland（或 X11），
//! 和主窗口在同一个进程里。
//!
//! 主窗口每次 `update` 完把开着的窗口要显示的东西整理成一份 [`WindowsSnapshot`] 交过去（变了才交）；窗口里的
//! 操作造主窗口原来就有的 [`Message`]，经通道送回来，主窗口照原来的 `update` 处理。状态、校验、保存只有主窗口
//! 那一份，这里只管画。哪些窗口开着也只有主窗口说了算：一个都不开了就丢掉 [`TondoWindows`]，界面线程关窗口、
//! 退出，不常驻。主窗口以后也换成 Tondo 时，去掉这一层传话，各窗口的界面原样能用。

mod app;
mod devices;
mod icon_picker;
#[cfg(test)]
mod launch_token_tests;
mod local_send;
#[cfg(test)]
mod outline_tests;
mod page;
mod pictures;
mod properties;
mod qr;
#[cfg(test)]
mod question_tests;
mod send_to_phone;
mod settings;
mod snapshot;
#[cfg(test)]
pub(crate) mod test_window;

use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

use crate::subscription::Subscription;
use bennu_tondo::launch_tokens::TokenReply;
use futures::SinkExt;
use tokio::sync::mpsc;
use tondo_ui::Handle;

use crate::model::Message;
pub(crate) use app::SideWindow;
use app::WindowsApp;
pub(crate) use settings::{
    setting_names, SettingPlace, SettingsDestination, SettingsWindow, SoughtSetting,
    SETTINGS_WINDOW_KEY,
};
pub(crate) use snapshot::WindowsSnapshot;

/// 合成器按它认这几个窗口：和主窗口一样，按 bennu.desktop 找图标、任务栏里归在一起。
const APP_ID: &str = "bennu";

/// 主窗口这边拿着的界面线程。丢掉它就关掉上面的窗口、线程退出。
pub(crate) struct TondoWindows {
    link: Arc<Mutex<Link>>,
    /// 上一份交过去的：一样的不再交，不叫醒界面线程。
    shown: WindowsSnapshot,
    /// 送回来的消息，订阅第一次跑起来时拿走。
    messages: Arc<Mutex<Option<mpsc::UnboundedReceiver<Message>>>>,
    /// 第几个界面线程：订阅按它认，关了再开换一份通道。
    generation: u64,
}

/// 两个线程之间：界面线程一开始跑就把句柄放进来；那之前交的快照、要关的话先记着，它开始时自己拿。
#[derive(Default)]
struct Link {
    handle: Option<Handle<WindowsApp>>,
    pending: Option<WindowsSnapshot>,
    closing: bool,
}

impl TondoWindows {
    /// 起一个界面线程开 `snapshot` 里的窗口，都挂在快照里的父窗口（主窗口导出的）下面。
    pub(crate) fn start(snapshot: WindowsSnapshot, generation: u64) -> Self {
        let (sender, receiver) = mpsc::unbounded_channel();
        let link = Arc::new(Mutex::new(Link::default()));
        let app = WindowsApp::new(
            snapshot.clone(),
            sender,
            Arc::clone(&link),
            tokio::runtime::Handle::current(),
        );
        let spawned = std::thread::Builder::new()
            .name("bennu-windows".to_owned())
            .spawn(move || {
                let runtime = tondo_ui::Runtime::new(app);
                if let Err(error) = tondo_linux::run(Box::new(runtime), APP_ID) {
                    tracing::error!(%error, "Tondo windows failed");
                }
            });
        if let Err(error) = spawned {
            tracing::error!(%error, "could not start the Tondo windows thread");
        }
        Self {
            link,
            shown: snapshot,
            messages: Arc::new(Mutex::new(Some(receiver))),
            generation,
        }
    }

    /// 交一份新的快照过去；和上一份一样就不交。
    pub(crate) fn show(&mut self, snapshot: WindowsSnapshot) {
        if snapshot == self.shown {
            return;
        }
        self.shown = snapshot.clone();
        let mut link = self.lock();
        match &link.handle {
            Some(handle) => handle.update(move |app| app.show(snapshot)),
            None => link.pending = Some(snapshot),
        }
    }

    /// 已经开着的窗口又要打开：提到前面。界面线程还没开始跑的话窗口刚开，本来就在前面。
    pub(crate) fn raise(&self, window: SideWindow) {
        if let Some(handle) = &self.lock().handle {
            handle.update(move |app| app.raise(window));
        }
    }

    /// 要开别的程序了，由这些窗口去要激活令牌；界面线程在退出时丢掉回话，照没有令牌开。
    pub(crate) fn ask_launch_token(&self, reply: TokenReply) {
        if let Some(handle) = &self.lock().handle {
            handle.update(move |app| app.launch_tokens.ask(reply));
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Link> {
        self.link
            .lock()
            .expect("锁里只放句柄、快照和一个标记，拿着锁时不会出错")
    }

    /// 窗口里送回来的消息。
    pub(crate) fn subscription(&self) -> Subscription<Message> {
        Subscription::run_with(
            Messages {
                generation: self.generation,
                receiver: Arc::clone(&self.messages),
            },
            messages_stream,
        )
    }
}

impl Drop for TondoWindows {
    fn drop(&mut self) {
        let mut link = self.lock();
        match &link.handle {
            Some(handle) => handle.update(WindowsApp::close_all),
            None => link.closing = true,
        }
    }
}

/// 订阅的身份：第几个界面线程。
#[derive(Clone)]
struct Messages {
    generation: u64,
    receiver: Arc<Mutex<Option<mpsc::UnboundedReceiver<Message>>>>,
}

impl PartialEq for Messages {
    fn eq(&self, other: &Self) -> bool {
        self.generation == other.generation
    }
}

impl Eq for Messages {}

impl Hash for Messages {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.generation.hash(state);
    }
}

fn messages_stream(messages: &Messages) -> impl futures::Stream<Item = Message> + 'static {
    let receiver = messages
        .receiver
        .lock()
        .expect("锁里只放接收端，拿着锁时不会出错")
        .take();
    bennu_ui_types::stream::channel(16, async move |mut output| {
        let Some(mut receiver) = receiver else {
            return;
        };
        while let Some(message) = receiver.recv().await {
            if output.send(message).await.is_err() {
                return;
            }
        }
    })
}
