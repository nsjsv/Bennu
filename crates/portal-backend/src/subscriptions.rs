//! 门户要一直听着的：D-Bus 桥、系统深浅色、看着的文件夹、预览的播放节拍和帧流，用 Tondo 的
//! [`tondo_ui::Subscription`] 描述，Tondo 外壳放进自己的 tokio 跑。窗口、键盘、指针事件 Tondo 外壳从框架的回调里拿。
//! 挂载判定读引擎活跃态，对齐主软件 app.rs。

use std::time::Duration;

use futures::stream::{self, BoxStream, Stream, StreamExt};
use std::pin::Pin;
use std::task::{Context, Poll};
use tondo_ui::Subscription;

use bennu_preview::animated_image_preview::animated_image_preview_subscription;
use bennu_preview::engine::{audio_preview_tick_subscription, video_preview_tick_subscription};
use bennu_preview::video_preview::video_preview_subscription;
use tokio::sync::mpsc;

use crate::dbus_file_chooser::BridgeEvent;
use crate::picker_session::{load_devices, SessionMessage};
use crate::{Message, PickerDaemon};

/// 门户要一直听着的（框架无关）。
pub(crate) fn subscription(daemon: &PickerDaemon) -> Subscription<Message> {
    let mut subscriptions = vec![
        Subscription::run(bridge_events),
        Subscription::run(system_look_changes),
    ];
    if daemon.uses_icon_theme() {
        subscriptions.push(Subscription::run(icon_theme_changes));
    }
    // 媒体播放/帧流订阅（主软件 app.rs 的 gating 模式：读引擎活跃态，
    // 播放结束/会话切换自然摘除）：音频/视频进度 tick（250ms）与动图/
    // 视频帧流（当前播放路径 + 代数 + 起播位置）。挂载判定在
    // active_media_streams（纯查询，单测锚点）。
    // 预览中的文本文件被追加/改写时跟着变；没有文本预览时是空订阅。
    subscriptions.push(
        daemon
            .preview
            .engine
            .text_file_watch_subscription()
            .map(Message::Preview),
    );
    // 文件夹预览：监视根和展开的文件夹、测量在跑时的读数节拍。
    subscriptions.push(
        daemon
            .preview
            .engine
            .folder_preview_subscription()
            .map(Message::Preview),
    );
    // 各选择窗的设备列表，和看着的文件夹：有变化就重读（订阅身份 = 窗口 + 文件夹，不再看的自然撤掉）。
    for (window, session) in &daemon.windows {
        subscriptions.push(Subscription::run_with(*window, device_lists));
        for directory in session.watched_directories() {
            subscriptions.push(Subscription::run_with(
                WatchedDirectory {
                    window: *window,
                    directory,
                },
                directory_changes,
            ));
        }
    }
    let media = active_media_streams(&daemon.preview.engine);
    if media.audio_tick {
        subscriptions.push(audio_preview_tick_subscription().map(Message::Preview));
    }
    if media.video_tick {
        subscriptions.push(video_preview_tick_subscription().map(Message::Preview));
    }
    if let Some((path, generation, position)) = media.animated_image {
        subscriptions.push(
            animated_image_preview_subscription(path, generation, position).map(Message::Preview),
        );
    }
    if let Some(segment) = media.video {
        subscriptions.push(video_preview_subscription(segment).map(Message::Preview));
    }
    Subscription::batch(subscriptions)
}

/// 设备列表：打开时读一次，插上、拔掉、挂上后再读。第一次还没读完就开始听，那期间插上的不会漏；
/// 两次读同时在跑也按先后报，先读的不会盖掉后读的。
pub(crate) fn device_lists(window: &bennu_ui_types::window::Id) -> impl Stream<Item = Message> {
    let window = *window;
    stream::once(async {})
        .chain(desktop_linux::storage_changes())
        .map(|()| load_devices())
        .buffered(2)
        .map(move |devices| {
            Message::Session(window, SessionMessage::SidebarPartLoaded(Box::new(devices)))
        })
        .chain(stream::pending())
}

/// 变化攒这么久报一次，与主程序同值：解压、批量复制时不至于每个文件重读一次。
const DIRECTORY_WATCH_DEBOUNCE: Duration = Duration::from_millis(250);

#[derive(Hash)]
struct WatchedDirectory {
    window: bennu_ui_types::window::Id,
    directory: std::path::PathBuf,
}

fn directory_changes(watched: &WatchedDirectory) -> BoxStream<'static, Message> {
    let window = watched.window;
    let directory = watched.directory.clone();
    let listened_to = directory.clone();
    stream::once(
        async move { file_core::watch_directory(&listened_to, DIRECTORY_WATCH_DEBOUNCE).await },
    )
    .flat_map(move |watcher| {
        let directory = directory.clone();
        stream::unfold(watcher, move |mut watcher| {
            let directory = directory.clone();
            async move {
                watcher.recv().await?;
                let changed = SessionMessage::DirectoryChanged { directory };
                Some((Message::Session(window, changed), watcher))
            }
        })
    })
    // 监视停了不再报，也不重开：订阅身份没变就一直挂着，换了文件夹才是新的一条。
    .chain(stream::pending())
    .boxed()
}

/// 系统的深浅色、强调色（主程序 runtime.rs 同一来源）：先报当前值，之后每切换一次报一次。
fn system_look_changes() -> impl Stream<Item = Message> {
    desktop_linux::system_appearance_changes()
        .map(|system| {
            Message::SystemLookChanged(bennu_theme::SystemLook::reported(
                system.prefers_dark,
                system.accent,
            ))
        })
        // 连不上 portal 时上面只出一项就结束，之后不再报。
        .chain(stream::pending())
}

/// 系统的图标主题（主程序 runtime.rs 同一来源）。
fn icon_theme_changes() -> impl Stream<Item = Message> {
    desktop_linux::icon_theme_changes()
        .map(Message::SystemIconThemeChanged)
        // 和深浅色一样，结束了不再报。
        .chain(stream::pending())
}

/// 媒体订阅挂载判定（纯查询，单测锚点）：四路订阅的活跃快照，
/// subscription() 据此挂载（gating 语义对齐主软件 app.rs）。
pub(crate) struct ActiveMediaStreams {
    pub(crate) audio_tick: bool,
    pub(crate) video_tick: bool,
    pub(crate) animated_image: Option<(std::path::PathBuf, u64, Duration)>,
    pub(crate) video: Option<bennu_preview::video_preview::VideoSegment>,
}

pub(crate) fn active_media_streams(
    engine: &bennu_preview::engine::PreviewEngine,
) -> ActiveMediaStreams {
    ActiveMediaStreams {
        audio_tick: engine.audio_preview_is_active(),
        video_tick: engine.video_preview_is_active(),
        animated_image: engine.active_animated_image_preview_stream(),
        video: engine.active_video_preview_stream(),
    }
}

/// D-Bus 桥流：首次 poll 取走全局通道，此后转发事件直到对端关闭。
struct BridgeEvents {
    source: BridgeSource,
}

enum BridgeSource {
    NotTaken,
    Live(mpsc::Receiver<BridgeEvent>),
    Ended,
}

fn bridge_events() -> BridgeEvents {
    BridgeEvents {
        source: BridgeSource::NotTaken,
    }
}

impl Stream for BridgeEvents {
    type Item = Message;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let stream = &mut *self;
        loop {
            match &mut stream.source {
                BridgeSource::NotTaken => match take_bridge_receiver() {
                    Some(receiver) => stream.source = BridgeSource::Live(receiver),
                    // 引导时先放进去才开始听，只有第二次听才会没有：那是程序错了，选择窗口再也开不出来，记下来。
                    None => {
                        tracing::error!(
                            "the D-Bus bridge was already taken: file chooser requests will not arrive"
                        );
                        stream.source = BridgeSource::Ended;
                    }
                },
                BridgeSource::Live(receiver) => {
                    return receiver.poll_recv(context).map(|event| {
                        event.map(|event| Message::Bridge(std::sync::Arc::new(event)))
                    })
                }
                BridgeSource::Ended => return Poll::Ready(None),
            }
        }
    }
}

fn take_bridge_receiver() -> Option<mpsc::Receiver<BridgeEvent>> {
    crate::BRIDGE_SLOT
        .get_or_init(|| std::sync::Mutex::new(None))
        .lock()
        .expect("桥的接收端只在引导时放进去、这里取走，拿着锁时不会出错")
        .take()
}
