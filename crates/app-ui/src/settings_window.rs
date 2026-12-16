//! 设置窗口：用 Tondo 画，在自己的界面线程上跑、自己连 Wayland（或 X11），和 iced 主窗口在同一个进程里。
//!
//! 主窗口每次 `update` 完把设置窗口要显示的东西整理成一份 [`SettingsSnapshot`] 交过去（变了才交）；设置窗口里
//! 的操作造主窗口原来就有的 [`Message`]，经通道送回来，主窗口照原来的 `update` 处理。改设置、存、校验这些行为
//! 只有主窗口那一份，这里只管画。窗口关掉后界面线程退出，不常驻。主窗口以后也换成 Tondo 时，去掉这一层传话，
//! 设置窗口的界面原样能用。

mod about;
mod action_editor;
mod actions;
mod app;
mod appearance;
mod confirm;
mod context_menus;
mod display;
mod general;
mod index;
mod index_status;
mod page;
mod preview;
mod search;
mod shortcuts;
mod snapshot;
#[cfg(test)]
mod tests;
mod transfer;

use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

use iced::futures::SinkExt;
use iced::Subscription;
use tokio::sync::mpsc;
use tondo_ui::Handle;

use crate::model::Message;
use app::{Placement, SettingsApp};
use bennu_state::StoredWindowSize;
pub(crate) use snapshot::SettingsSnapshot;

/// 合成器按它认设置窗口（窗口规则、图标），和原来的 iced 设置窗口一样。
const APP_ID: &str = "bennu-settings";
/// 记住的窗口大小里设置窗口用的名字。
pub(crate) const SETTINGS_WINDOW_KEY: &str = "settings";

/// 主窗口这边拿着的设置窗口。丢掉它就关窗口。
pub(crate) struct SettingsWindow {
    link: Arc<Mutex<Link>>,
    /// 上一份交过去的：一样的不再交，不叫醒设置窗口。
    shown: SettingsSnapshot,
    /// 送回来的消息，订阅第一次跑起来时拿走。
    messages: Arc<Mutex<Option<mpsc::UnboundedReceiver<Message>>>>,
    /// 第几次打开：订阅按它认，关了再开换一份通道。
    generation: u64,
    /// 开在哪块屏幕上（不含界面字号放大的逻辑像素，记大小时按它分开记）、一开始多大、用户拖成了多大
    /// （都是放大前的逻辑像素）。
    screen: Option<(u32, u32)>,
    opened_at: (u32, u32),
    dragged_to: Option<(u32, u32)>,
}

/// 开在哪块屏幕上（记大小时按它分开记）、开多大。屏幕按不含界面字号放大的大小认：改了字号还是同一块
/// 屏幕、同一份记住的大小。
fn opening_size(
    zoom: f32,
    screen: Option<(f32, f32)>,
    remembered: &[StoredWindowSize],
) -> (Option<(u32, u32)>, (u32, u32)) {
    let screen_key = screen.map(|(width, height)| {
        (
            (width * zoom).round() as u32,
            (height * zoom).round() as u32,
        )
    });
    let remembered = remembered
        .iter()
        .find(|each| Some(each.screen) == screen_key)
        .map(|each| each.size);
    (screen_key, app::initial_size(screen, remembered))
}

/// 两个线程之间：设置窗口的界面线程一开始跑就把句柄放进来；那之前交的快照、要关的话先记着，它开始时自己拿。
#[derive(Default)]
struct Link {
    handle: Option<Handle<SettingsApp>>,
    pending: Option<SettingsSnapshot>,
    closing: bool,
}

impl SettingsWindow {
    /// 开一个设置窗口（开一个界面线程跑它），挂在 `parent`（主窗口导出的）下面。`screen` 是主窗口所在的屏幕
    /// 多大（主窗口的逻辑像素，已含界面字号的放大，和设置窗口放大前的单位一样）；这块屏幕上记过大小
    /// （`remembered`）就照它开，没记过开默认大小。
    pub(crate) fn open(
        snapshot: SettingsSnapshot,
        generation: u64,
        parent: Option<tondo::Parent>,
        screen: Option<(f32, f32)>,
        remembered: &[StoredWindowSize],
    ) -> Self {
        let (screen_key, size) = opening_size(snapshot.zoom, screen, remembered);
        let (sender, receiver) = mpsc::unbounded_channel();
        let link = Arc::new(Mutex::new(Link::default()));
        let app = SettingsApp::new(
            snapshot.clone(),
            sender,
            Arc::clone(&link),
            Placement { parent, size },
        );
        let spawned = std::thread::Builder::new()
            .name("bennu-settings".to_owned())
            .spawn(move || {
                let runtime = tondo_ui::Runtime::new(app);
                if let Err(error) = tondo_linux::run(Box::new(runtime), APP_ID) {
                    tracing::error!(%error, "settings window failed");
                }
            });
        if let Err(error) = spawned {
            tracing::error!(%error, "could not start the settings window thread");
        }
        Self {
            link,
            shown: snapshot,
            messages: Arc::new(Mutex::new(Some(receiver))),
            generation,
            screen: screen_key,
            opened_at: size,
            dragged_to: None,
        }
    }

    /// 用户把窗口拖成了 `size`（放大前的逻辑像素）。
    pub(crate) fn resized(&mut self, size: (u32, u32)) {
        self.dragged_to = Some(size);
    }

    /// 关的时候要记下的大小：拖过、和开的时候不一样，又知道是哪块屏幕。
    pub(crate) fn size_to_remember(&self) -> Option<StoredWindowSize> {
        let size = self.dragged_to.filter(|size| *size != self.opened_at)?;
        Some(StoredWindowSize {
            screen: self.screen?,
            size,
        })
    }

    /// 测试里当作开着的设置窗口：不开线程、不连显示服务器。
    #[cfg(test)]
    pub(crate) fn detached() -> Self {
        let (_, receiver) = mpsc::unbounded_channel();
        Self {
            link: Arc::new(Mutex::new(Link::default())),
            shown: SettingsSnapshot::empty(),
            messages: Arc::new(Mutex::new(Some(receiver))),
            generation: 0,
            screen: None,
            opened_at: (0, 0),
            dragged_to: None,
        }
    }

    /// 交一份新的快照过去；和上一份一样就不交。
    pub(crate) fn show(&mut self, snapshot: SettingsSnapshot) {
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

    /// 已经开着时再要打开：提到前面。界面线程还没开始跑的话窗口刚开，本来就在前面。
    pub(crate) fn raise(&self) {
        if let Some(handle) = &self.lock().handle {
            handle.update(SettingsApp::raise);
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Link> {
        self.link
            .lock()
            .expect("锁里只放句柄、快照和一个标记，拿着锁时不会出错")
    }

    /// 设置窗口送回来的消息。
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

impl Drop for SettingsWindow {
    fn drop(&mut self) {
        let mut link = self.lock();
        match &link.handle {
            Some(handle) => handle.update(SettingsApp::close),
            None => link.closing = true,
        }
    }
}

/// 订阅的身份：第几次打开的那个窗口。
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

fn messages_stream(messages: &Messages) -> impl iced::futures::Stream<Item = Message> + 'static {
    let receiver = messages
        .receiver
        .lock()
        .expect("锁里只放接收端，拿着锁时不会出错")
        .take();
    iced::stream::channel(16, async move |mut output| {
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
