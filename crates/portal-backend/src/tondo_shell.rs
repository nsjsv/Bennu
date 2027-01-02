//! 用 Tondo 跑文件选择门户。门户的状态（[`PickerDaemon`]）
//! 就在 Tondo 的界面线程上：它交回的活（[`Task`]）放进 tokio 跑，一步步交回来按顺序处理；它要听的
//! （[`crate::subscriptions::subscription`]）每次处理完消息对一遍，同一条接着跑，没了的停掉、新的开起来。窗口跟着
//! 状态走：有一个选择会话就报一个窗口，没有窗口时照样常驻（D-Bus 随时会来新请求）。见
//! `.trellis/tasks/12-19-tondo-portal/design.md` 第 2 步。

mod columns;
mod editing;
mod files;
mod footer;
mod keys;
mod phone_receive;
mod preview;
mod sidebar;
mod thumbnails;
mod toolbar;
mod view;

use std::collections::HashMap;

use bennu_localization::tr;
use bennu_tondo::launch_tokens::LaunchTokens;
use bennu_tondo::{GpuUse, Pictures};
use bennu_ui_types::window;
use futures::channel::oneshot;
use futures::StreamExt;
use tondo::{KeyInput, PointerButton, Transfer};
use tondo_ui::{
    Activation, App, ClipboardRead, ClipboardWrite, Element, Handle, Labels, Rendering, Theme,
    Window, WindowId, WindowState,
};

use crate::picker_session::SessionMessage;
use crate::task::{
    Action, ClipboardBytes, PortalField, PortalRequest, Task, TextSelection, WindowAction,
};
use crate::{Message, PickerDaemon};

/// 程序名：窗口规则按它写（调用方没给父窗口时选择窗不会自动悬浮），和主程序的 `bennu-*` 窗口一家。
const APP_ID: &str = "bennu-filechooser";

/// `zoom` 是主程序设置里的界面字号，`gpu_works` 是启动时在显卡上真画出过一帧。
pub(crate) fn run(zoom: f32, gpu_works: bool) -> Result<(), tondo_linux::RunError> {
    let executor = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("bennu-portal-tasks")
        .build()
        .expect("建 tokio 运行时只在系统资源耗尽时失败，那样也开不了窗口");
    // 读主题、预览设置时会起 tokio 的活。
    let runtime = executor.enter();
    let daemon = PickerDaemon::new();
    drop(runtime);
    let shell = PortalShell::new(daemon, executor, zoom, gpu_works);
    tondo_linux::run(Box::new(tondo_ui::Runtime::new(shell)), APP_ID)
}

pub(crate) struct PortalShell {
    zoom: f32,
    gpu_works: bool,
    daemon: PickerDaemon,
    executor: tokio::runtime::Runtime,
    handle: Option<Handle<PortalShell>>,
    /// 正在听的：编号是 [`tondo_ui::Subscription`] 认的那个。
    listening: HashMap<u64, tokio::task::AbortHandle>,
    windows: PickerWindows,
    pictures: Pictures,
    /// 解好了的缩略图像素（画界面时要，所以包一层能在只读时改的）。
    thumbnails: std::cell::RefCell<bennu_tondo::Thumbnails>,
    preview_window: preview::PreviewWindowShell,
    /// 预览里的图换成 Tondo 的（画界面时要）。
    /// 每个窗口在哪块屏幕上（平台说过的）：预览量屏幕时答开它的那个选择窗所在的。
    screens: HashMap<WindowId, tondo::Screen>,
    /// 各会话（按请求路径）里键盘在哪个输入框（门户要的，或者用户点进去的），拿到焦点时怎么选。不在里面的，键盘归列表。
    focus: HashMap<String, Focus>,
    /// 门户要放进剪贴板的，框架下次来取。
    clipboard_writes: Vec<ClipboardWrite>,
    /// 这个选择窗要读剪贴板，还没交给平台。
    paste_wanted: Option<WindowId>,
    /// 要把键盘交给预览内容，还没交。
    content_keyboard: bool,
    launch_tokens: LaunchTokens,
}

/// 一个会话里键盘在哪个输入框。
#[derive(Clone, Debug, PartialEq)]
struct Focus {
    field: PortalField,
    selection: TextSelection,
    /// 要过几次全选：框已经有焦点时再要一次（又按了 Ctrl+L），也得再选上。
    select_all_requests: u64,
    /// 光标放到字的末尾（打字跳进地址栏以后接着打）。
    at_end: bool,
}

/// 选择窗在 Tondo 里的编号、开窗时多大、窗口管理器给的状态。门户按 `window::Id` 认会话（只当唯一编号用），
/// 这里对上 Tondo 的。
#[derive(Default)]
struct PickerWindows {
    ids: HashMap<window::Id, WindowId>,
    portal: HashMap<WindowId, window::Id>,
    next: WindowId,
    opened_size: HashMap<WindowId, (u32, u32)>,
    states: HashMap<WindowId, WindowState>,
    /// 门户要把它提到前面（开窗、关了预览把焦点还回来）：换成新的一次平台就提一次。
    activations: HashMap<WindowId, Activation>,
    /// 在等剪贴板内容的选择窗，内容交给谁；窗口没了跟着作废。
    paste_replies: HashMap<WindowId, oneshot::Sender<ClipboardBytes>>,
}

impl PickerWindows {
    /// 跟上会话：新会话给一个编号，记下开窗多大；没了的忘掉。
    fn follow(&mut self, daemon: &PickerDaemon) {
        for (portal, session) in &daemon.windows {
            if self.ids.contains_key(portal) {
                continue;
            }
            self.next += 1;
            let id = self.next;
            self.ids.insert(*portal, id);
            self.portal.insert(id, *portal);
            let memory = crate::location::load_portal_memory();
            let size = memory
                .window_size()
                .unwrap_or_else(crate::window_size::window_size);
            self.opened_size
                .insert(id, (size.width as u32, size.height as u32));
            self.activations.insert(id, Activation::new(None));
            tracing::debug!(request = session.request_path(), id, "picker window opened");
        }
        let gone: Vec<WindowId> = self
            .portal
            .iter()
            .filter(|(_, portal)| !daemon.windows.contains_key(portal))
            .map(|(id, _)| *id)
            .collect();
        for id in gone {
            let portal = self.portal.remove(&id).expect("刚从里面数出来的");
            self.ids.remove(&portal);
            self.opened_size.remove(&id);
            self.states.remove(&id);
            self.activations.remove(&id);
            self.paste_replies.remove(&id);
        }
    }

    fn portal(&self, window: WindowId) -> Option<window::Id> {
        self.portal.get(&window).copied()
    }

    fn state(&self, window: WindowId) -> WindowState {
        self.states.get(&window).copied().unwrap_or_default()
    }
}

impl PortalShell {
    fn new(
        daemon: PickerDaemon,
        executor: tokio::runtime::Runtime,
        zoom: f32,
        gpu_works: bool,
    ) -> Self {
        PortalShell {
            zoom,
            gpu_works,
            daemon,
            executor,
            handle: None,
            listening: HashMap::new(),
            windows: PickerWindows::default(),
            pictures: Pictures::default(),
            thumbnails: std::cell::RefCell::default(),
            preview_window: preview::PreviewWindowShell::default(),
            screens: HashMap::new(),
            focus: HashMap::new(),
            clipboard_writes: Vec::new(),
            paste_wanted: None,
            content_keyboard: false,
            launch_tokens: LaunchTokens::default(),
        }
    }

    /// 控件、后台交回来的消息都从这里进门户的状态机。
    pub(crate) fn dispatch(&mut self, message: Message) {
        // 门户处理消息时会直接起 tokio 的活（读目录、读侧栏），要在运行时里面。
        let _runtime = self.executor.enter();
        let task = crate::update(&mut self.daemon, message);
        self.windows.follow(&self.daemon);
        let sessions = &self.daemon.windows;
        self.focus.retain(|request_path, _| {
            let mut open = sessions
                .values()
                .map(crate::picker_session::PickerSession::request_path);
            open.any(|open| open == request_path)
        });
        self.preview_window.follow(&self.daemon.preview.engine);
        self.pictures
            .system_icons
            .follow(self.daemon.icon_theme_in_use());
        self.spawn(task);
        self.listen();
    }

    /// 界面是深色的：彩色文件图标、标签色按它挑深浅。
    fn dark(&self) -> bool {
        self.daemon.look.theme.mode == bennu_theme::AppearanceMode::Dark
    }

    /// 发给窗口 `window` 的会话。
    fn session_message(&mut self, window: window::Id, message: SessionMessage) {
        self.dispatch(Message::Session(window, message));
    }

    fn spawn(&self, task: Task<Message>) {
        let (Some(stream), Some(handle)) = (task.into_stream(), self.handle.clone()) else {
            return;
        };
        self.executor.spawn(async move {
            let mut stream = stream;
            while let Some(action) = stream.next().await {
                match action {
                    Action::Output(message) => handle.update(move |shell| shell.dispatch(message)),
                    Action::Request(request) => handle.update(move |shell| shell.perform(request)),
                }
            }
        });
    }

    /// 对一遍要听的：同一条接着跑，没了的停掉，新的开起来。
    fn listen(&mut self) {
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let wanted = crate::subscriptions::subscription(&self.daemon).into_streams();
        let mut still = HashMap::with_capacity(wanted.len());
        for (identity, start) in wanted {
            let running = self.listening.remove(&identity).unwrap_or_else(|| {
                let handle = handle.clone();
                let mut stream = start();
                self.executor
                    .spawn(async move {
                        while let Some(message) = stream.next().await {
                            handle.update(move |shell| shell.dispatch(message));
                        }
                    })
                    .abort_handle()
            });
            still.insert(identity, running);
        }
        for (_, stale) in self.listening.drain() {
            stale.abort();
        }
        self.listening = still;
    }

    /// 门户要窗口做的事。
    fn perform(&mut self, request: PortalRequest) {
        match request {
            PortalRequest::Focus {
                request_path,
                field,
                selection,
            } => {
                let held = self.focus.get(&request_path);
                let asked = held
                    .filter(|focus| focus.field == field)
                    .map_or(0, |focus| focus.select_all_requests);
                let select_all_requests = match selection {
                    TextSelection::All => asked + 1,
                    TextSelection::Keep | TextSelection::Range { .. } => asked,
                };
                self.focus.insert(
                    request_path,
                    Focus {
                        field,
                        selection,
                        select_all_requests,
                        at_end: false,
                    },
                );
            }
            PortalRequest::MoveCursorToEnd {
                request_path,
                field,
            } => match self.focus.get_mut(&request_path) {
                Some(focus) if focus.field == field => focus.at_end = true,
                _ => {
                    self.focus.insert(
                        request_path,
                        Focus {
                            at_end: true,
                            ..Focus::taken(field)
                        },
                    );
                }
            },
            PortalRequest::WriteClipboard(text) => {
                self.clipboard_writes
                    .push(ClipboardWrite::Clipboard(Transfer::Text(text)));
            }
            PortalRequest::ReadClipboard { window, reply } => {
                // 窗口在这之前关了：丢掉回话，没什么可粘贴的了。
                if let Some(&id) = self.windows.ids.get(&window) {
                    self.paste_wanted = Some(id);
                    self.windows.paste_replies.insert(id, reply);
                }
            }
            PortalRequest::Window { window, action } => self.window_action(window, action),
            PortalRequest::LaunchToken(reply) => self.launch_tokens.ask(reply),
            PortalRequest::Preview(request) => self.perform_preview(request),
        }
    }

    fn window_action(&mut self, window: window::Id, action: WindowAction) {
        match action {
            // 窗口关了：门户照「窗口没了」收尾，收完 [`App::windows`] 不再报它。
            WindowAction::Close => self.dispatch(Message::WindowClosed(window)),
            WindowAction::GainFocus if self.daemon.preview.is_preview_window(window) => {
                self.preview_window.activation = Some(Activation::new(None));
            }
            WindowAction::GainFocus => {
                if let Some(id) = self.windows.ids.get(&window) {
                    self.windows.activations.insert(*id, Activation::new(None));
                }
            }
        }
    }

    fn perform_preview(&mut self, request: bennu_preview::task::PreviewRequest) {
        use bennu_preview::task::PreviewRequest;
        match request {
            PreviewRequest::WriteClipboard { target, text } => {
                self.clipboard_writes.push(match target {
                    bennu_preview::text_document::ClipboardTarget::Standard => {
                        ClipboardWrite::Clipboard(Transfer::Text(text))
                    }
                    bennu_preview::text_document::ClipboardTarget::Primary => {
                        ClipboardWrite::Primary(text)
                    }
                });
            }
            // 答预览窗口所在的屏幕，还没开好时答开它的选择窗所在的；都不知道时丢掉回话，等的那边当没量到。
            PreviewRequest::MeasureDisplay(reply) => {
                let engine = &self.daemon.preview.engine;
                let owner = engine
                    .owner_window
                    .and_then(|owner| self.windows.ids.get(&owner));
                let screen = self
                    .screens
                    .get(&preview::PREVIEW_WINDOW)
                    .or_else(|| owner.and_then(|owner| self.screens.get(owner)));
                if let Some(screen) = screen {
                    // 等的那件活已经被丢掉时没人收，不用管。
                    let _ = reply.send(Some(bennu_preview::preview::DisplayMetrics {
                        pixels: bennu_ui_types::Size::new(screen.pixels.0, screen.pixels.1),
                        scale_factor: screen.scale as f32,
                    }));
                }
            }
            PreviewRequest::FocusWindow(_) => {
                self.preview_window.activation = Some(Activation::new(None));
            }
            PreviewRequest::FocusContentKeyboard => self.content_keyboard = true,
        }
    }

    /// 会话 `request_path` 的输入框 `field` 现在该不该有焦点、拿到时选哪段（字节）。
    fn field_focus(&self, request_path: &str, field: PortalField, text: &str) -> FieldFocus {
        match self.focus.get(request_path) {
            Some(focus) if focus.field == field => FieldFocus {
                focused: true,
                select: Some(selected_bytes(text, focus)),
                select_all_requests: focus.select_all_requests,
            },
            _ => FieldFocus {
                focused: false,
                select: None,
                select_all_requests: 0,
            },
        }
    }

    /// 输入框 `field` 拿到、丢了焦点：记下来，焦点探查和下一次描述照它。
    fn field_focused(&mut self, request_path: &str, field: PortalField, focused: bool) {
        let held = self.focus.get(request_path);
        let this = held.is_some_and(|focus| focus.field == field);
        match (focused, this) {
            (true, false) => {
                self.focus
                    .insert(request_path.to_owned(), Focus::taken(field));
            }
            (false, true) => {
                self.focus.remove(request_path);
            }
            (true, true) | (false, false) => {}
        }
    }

    /// 键盘归列表：没有输入框拿着它。
    fn list_takes_keys(&self, session: &crate::picker_session::PickerSession) -> bool {
        !self.focus.contains_key(session.request_path())
    }
}

impl Focus {
    /// 用户点进、按 Tab 进了 `field`：里面选着的不动。
    fn taken(field: PortalField) -> Self {
        Self {
            field,
            selection: TextSelection::Keep,
            select_all_requests: 0,
            at_end: false,
        }
    }
}

/// 输入框这一次描述时的焦点。
pub(crate) struct FieldFocus {
    focused: bool,
    select: Option<std::ops::Range<usize>>,
    select_all_requests: u64,
}

/// 门户按字素数说选哪段，输入框按字节选。
fn selected_bytes(text: &str, focus: &Focus) -> std::ops::Range<usize> {
    use unicode_segmentation::UnicodeSegmentation;
    let bytes: Vec<usize> = text
        .grapheme_indices(true)
        .map(|(at, _)| at)
        .chain([text.len()])
        .collect();
    let at = |graphemes: usize| bytes[graphemes.min(bytes.len() - 1)];
    if focus.at_end {
        return text.len()..text.len();
    }
    match focus.selection {
        TextSelection::Keep => text.len()..text.len(),
        TextSelection::All => 0..text.len(),
        TextSelection::Range { start, end } => at(start)..at(end),
    }
}

impl App for PortalShell {
    /// 每个选择会话一个窗口；调用方给了父窗口就挂在它下面、模态。
    fn windows(&self) -> Vec<Window> {
        let mut windows: Vec<Window> = self
            .daemon
            .windows
            .iter()
            .filter_map(|(portal, session)| {
                let id = *self.windows.ids.get(portal)?;
                let mut window = Window::new(id, session.window_title())
                    .backdrop(self.daemon.look.window_transparency.backdrop());
                if let Some(size) = self.windows.opened_size.get(&id) {
                    window.size = *size;
                }
                let min = crate::window_size::window_min_size();
                window.min_size = (min.width as u32, min.height as u32);
                if let Some(parent) = self.daemon.pending_parents.get(portal) {
                    window.parent = Some(parent.clone());
                    window.modal = true;
                }
                window.activation = self.windows.activations.get(&id).cloned();
                Some(window)
            })
            .collect();
        // 先开的在前：编号按开的先后给（预览窗口编号最大，在最后）。
        windows.extend(preview::window(self));
        windows.sort_by_key(|window| window.id);
        windows
    }

    /// 窗口都关了也常驻：下一个请求来了直接开窗（热启动）。
    fn background_work(&self) -> bool {
        true
    }

    fn launches(&self) -> Vec<u64> {
        self.launch_tokens.waiting()
    }

    fn launch_token(&mut self, id: u64, token: Option<String>) {
        self.launch_tokens.arrived(id, token);
    }

    /// 预览开着自己的窗口时内容在那里，否则在开预览的那个选择窗里。
    fn take_keyboard(&mut self, window: WindowId) -> bool {
        preview::content_window(self) == Some(window) && std::mem::take(&mut self.content_keyboard)
    }

    /// 放着视频的窗口能用显卡画就用，别的照设置里的「显卡加速」，和主程序一样。暂停了还算，接着放时不用再换。
    fn rendering(&self, window: WindowId) -> Rendering {
        let shows_video = preview::content_window(self) == Some(window)
            && self.daemon.preview.engine.video_preview.is_some();
        let gpu_use = match shows_video {
            true => GpuUse::Always,
            false => self.daemon.look.gpu_use,
        };
        gpu_use.rendering(self.gpu_works)
    }

    fn clipboard_read(&mut self, window: WindowId) -> Option<ClipboardRead> {
        self.paste_wanted
            .take_if(|wanted| *wanted == window)
            .map(|_| ClipboardRead::Format(&desktop_linux::DESKTOP_CLIPBOARD_MIMES))
    }

    fn pasted_format(&mut self, window: WindowId, read: ClipboardBytes) {
        if let Some(reply) = self.windows.paste_replies.remove(&window) {
            // 问的那件活已经被丢掉时没人收，不用管。
            let _ = reply.send(read);
        }
    }

    fn view(&self, window: WindowId) -> Element<Self> {
        if window == preview::PREVIEW_WINDOW {
            return preview::view(self);
        }
        match self.windows.portal(window) {
            Some(portal) => view::picker_window(self, portal, window),
            None => tondo_ui::space(0, 0).into(),
        }
    }

    fn theme(&self) -> Theme {
        let look = &self.daemon.look;
        bennu_tondo::theme::of(
            &look.theme,
            look.color_scheme,
            look.accent_color,
            look.sidebar_style,
            look.window_transparency,
            look.corner_roundness,
            look.clickable_pointer,
        )
    }

    fn zoom(&self) -> f32 {
        self.zoom
    }

    fn animations(&self) -> bool {
        self.daemon.look.animations
    }

    fn labels(&self) -> Labels {
        Labels {
            cut: tr!("Cut"),
            copy: tr!("Copy"),
            paste: tr!("Paste"),
            select_all: tr!("Select All"),
            remove: tr!("Remove"),
        }
    }

    fn clipboard_writes(&mut self) -> Vec<ClipboardWrite> {
        std::mem::take(&mut self.clipboard_writes)
    }

    /// 关窗口（窗口管理器的关闭、自己画的关闭按钮）：门户先放掉借着窗口的东西、回复「取消」，再关。
    fn close(&mut self, window: WindowId) -> bool {
        if window == preview::PREVIEW_WINDOW {
            self.preview_window_closed();
            return true;
        }
        if let Some(portal) = self.windows.portal(window) {
            self.dispatch(Message::WindowCloseRequested(portal));
        }
        true
    }

    /// 门户按窗口多大排网格列数、记下次开窗多大。
    fn resized(&mut self, window: WindowId, (width, height): (u32, u32)) {
        if window == preview::PREVIEW_WINDOW {
            return self.preview_window_resized((width, height));
        }
        if let Some(portal) = self.windows.portal(window) {
            self.dispatch(Message::WindowResized {
                window: portal,
                width: width as f32,
                height: height as f32,
            });
        }
    }

    /// 窗口有了、没了焦点告诉门户（预览窗失焦自动关读这个）；最大化着没有，窗口按钮照它换。
    fn window_state(&mut self, window: WindowId, state: WindowState) {
        if window == preview::PREVIEW_WINDOW {
            return self.preview_window_state(state);
        }
        let was_active = self.windows.state(window).active;
        self.windows.states.insert(window, state);
        let Some(portal) = self.windows.portal(window) else {
            return;
        };
        crate::window_frames::accept_maximize_observed(&mut self.daemon, portal, state.maximized);
        match (was_active, state.active) {
            (false, true) => self.dispatch(Message::WindowFocused(portal)),
            (true, false) => self.dispatch(Message::WindowUnfocused(portal)),
            _ => {}
        }
    }

    /// 控件没用掉的键按门户的键盘路由办。Tab 不算用掉，框架拿它换焦点。
    fn shortcut(&mut self, window: WindowId, key: &KeyInput) -> bool {
        // 预览窗口里的键也交给门户：空格、Esc 在那里是关预览。
        let portal = match window == preview::PREVIEW_WINDOW {
            true => self.daemon.preview.engine.preview_window,
            false => self.windows.portal(window),
        };
        let Some(portal) = portal else {
            return false;
        };
        let Some((pressed, modifiers)) = keys::routed_key(key) else {
            return false;
        };
        self.dispatch(Message::KeyPressed {
            window: portal,
            key: pressed,
            modifiers,
        });
        key.key != tondo::Key::Tab
    }

    /// 鼠标侧键在选择窗里后退、前进。
    fn pressed(&mut self, window: WindowId, button: PointerButton) -> bool {
        let Some(portal) = self.windows.portal(window) else {
            return false;
        };
        let message = match button {
            PointerButton::Back => SessionMessage::NavigateBack,
            PointerButton::Forward => SessionMessage::NavigateForward,
            PointerButton::Primary
            | PointerButton::Middle
            | PointerButton::Secondary
            | PointerButton::Other => return false,
        };
        self.session_message(portal, message);
        true
    }

    /// 门户按按着的修饰键合成点选手势、拖放动作。
    fn modifiers(&mut self, _window: WindowId, held: tondo::Modifiers) -> bool {
        self.dispatch(Message::ModifiersChanged(keys::routed_modifiers(held)));
        true
    }

    /// 窗口挪到别的屏幕、屏幕变了：记下来，预览量屏幕时用。
    fn screen(&mut self, window: WindowId, screen: tondo::Screen) {
        self.screens.insert(window, screen);
    }

    fn started(&mut self, handle: Handle<Self>) {
        self.pictures.system_icons.fetch_on(
            self.executor.handle().clone(),
            handle.clone(),
            |shell| &mut shell.pictures.system_icons,
            |shell| shell.dispatch(crate::Message::IconThemeWanted),
        );
        self.handle = Some(handle);
        self.listen();
    }
}

#[cfg(test)]
mod window_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use bennu_preview::preview::VideoPreviewPlayback;

    #[test]
    fn the_gpu_paints_videos_right_away_and_the_rest_as_chosen_in_the_settings() {
        let executor = tokio::runtime::Runtime::new().expect("build runtime");
        let mut shell = PortalShell::new(crate::test_daemon(), executor, 1.0, true);
        let (picker, preview) = (window::Id::unique(), window::Id::unique());
        shell.windows.ids.insert(picker, 1);
        shell.daemon.preview.engine.owner_window = Some(picker);
        shell.daemon.preview.engine.preview_window = Some(preview);
        assert_eq!(shell.rendering(preview::PREVIEW_WINDOW), Rendering::Auto);

        let playback = VideoPreviewPlayback::ready("/videos/clip.mp4".into(), None, false);
        shell.daemon.preview.engine.video_preview = Some(playback);
        assert_eq!(shell.rendering(preview::PREVIEW_WINDOW), Rendering::Gpu);
        assert_eq!(shell.rendering(1), Rendering::Auto);

        shell.daemon.preview.engine.video_preview = None;
        shell.daemon.look.gpu_use = GpuUse::Always;
        for window in [preview::PREVIEW_WINDOW, 1] {
            assert_eq!(shell.rendering(window), Rendering::Gpu);
        }
    }
}
