//! 用 Tondo 跑主窗口（阶段 2，开发开关 `BENNU_TONDO_MAIN` 后面；iced 版照常是默认）。状态机（`FileBrowser`）
//! 就在 Tondo 的界面线程上：它交回的活（[`Task`]）放进 tokio 跑，一步步交回来按顺序处理；它要听的
//! （[`Subscription`]）每次处理完消息对一遍，同一条接着跑，没了的停掉、新的开起来。见
//! `.trellis/tasks/12-17-tondo-main-window/design.md`。

mod archive_creation;
mod batch_rename;
mod bottom_bar;
mod checksum;
mod columns;
mod convert;
mod convert_video;
mod dialogs;
mod dock;
mod dock_actions;
mod dock_folders;
mod dock_info;
mod dock_tasks;
mod files;
mod keys;
mod menu;
mod network;
mod new_folders;
mod open_with;
mod pictures;
mod preview_pictures;
mod preview_window;
mod search_bar;
mod search_rows;
mod secrets;
mod shortcut_help;
mod sidebar;
mod super_box;
mod tabs;
mod tag_editor;
mod task_indicator;
mod terminal;
mod terminal_grid;
mod thumbnails;
mod toolbar;
mod transfer_dialogs;
mod trash_notice;
mod view;

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use desktop_linux::{DesktopActivationEvent, DesktopActivationRuntime};
use futures::StreamExt;
use tondo::{KeyInput, Transfer};
use tondo_ui::{
    App, ClipboardRead, ClipboardWrite, Element, Handle, Labels, Theme, Window, WindowId,
    WindowState, MAIN_WINDOW,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::app::{slow_ui_trace, FileBrowser};
use crate::command_line::ApplicationLaunchRequest;
use crate::model::{BrowserViewMode, Message, ScrollbarRegion, SearchWorkspaceSessionId};
use crate::startup_rendering::StartupRenderingEnvironment;
use crate::task::{Action, Task};
use crate::ui_request::{
    ClipboardTarget, TextField, TextFocus, TextSelection, UiRequest, WindowRequest,
};
use pictures::Pictures;

const APP_ID: &str = "bennu";

pub(crate) fn run(
    application_launch_request: ApplicationLaunchRequest,
    file_manager_activation: Option<Arc<DesktopActivationRuntime>>,
    initial_desktop_activation: Option<DesktopActivationEvent>,
    startup_rendering_environment: StartupRenderingEnvironment,
) -> Result<(), tondo_linux::RunError> {
    let executor = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("bennu-tasks")
        .build()
        .expect("建 tokio 运行时只在系统资源耗尽时失败，那样也开不了窗口");
    // 状态机建起来时就可能起 tokio 的活。
    let runtime = executor.enter();
    let (browser, boot) = FileBrowser::boot_for_tondo(
        application_launch_request,
        file_manager_activation,
        initial_desktop_activation,
        startup_rendering_environment,
    );
    drop(runtime);
    let shell = MainShell {
        browser,
        executor,
        handle: None,
        boot: Some(boot),
        listening: HashMap::new(),
        pictures: Pictures::default(),
        window_state: WindowState::default(),
        search_focused: false,
        rename_focus: None,
        filter_panel: None,
        thumbnails: RefCell::default(),
        preview_pictures: preview_pictures::PreviewPictures::default(),
        application_icons: open_with::ApplicationIcons::default(),
        preview_window: preview_window::PreviewWindowShell::default(),
        screen: None,
        last_error: RefCell::default(),
        clipboard_writes: Vec::new(),
        clipboard_read: None,
        paste_reply: None,
    };
    tondo_linux::run(Box::new(tondo_ui::Runtime::new(shell)), APP_ID)
}

pub(crate) struct MainShell {
    pub(crate) browser: FileBrowser,
    executor: tokio::runtime::Runtime,
    handle: Option<Handle<MainShell>>,
    /// 启动时的活：界面线程开始跑、有了句柄才能交回结果，那时再放出去。
    boot: Option<Task<Message>>,
    /// 正在听的：编号是 [`crate::subscription::Subscription`] 认的那个。
    listening: HashMap<u64, tokio::task::AbortHandle>,
    pictures: Pictures,
    /// 窗口管理器说的：最大化没有、能做什么（自己画的窗口按钮照它）。
    window_state: WindowState,
    /// 搜索框拿着键盘焦点：这时文件列表不要焦点（快捷键、Ctrl+F 把焦点给搜索框）。
    search_focused: bool,
    /// 状态机要改名框拿焦点了（开始改名时说），拿到时选中哪一段（字节）。记着是哪个文件的：换了一个改名，
    /// 等状态机再说一次才给焦点，不拿上一个的选法。
    rename_focus: Option<(PathBuf, Option<Range<usize>>)>,
    /// 搜索筛选条上开着的要打字的小面板，和它是哪一次搜索的：换了一次搜索就不再开着。
    filter_panel: Option<(SearchWorkspaceSessionId, search_bar::FilterPanel)>,
    /// 解好的缩略图：画界面时（只借用）发现缺了才去解，所以在 `RefCell` 里。
    thumbnails: RefCell<thumbnails::Thumbnails>,
    /// 预览里正在看的图换成的 Tondo 的图。
    preview_pictures: preview_pictures::PreviewPictures,
    /// 打开方式里的程序图标换成的 Tondo 的图。
    application_icons: open_with::ApplicationIcons,
    /// 空格开的预览窗口：要它改成多大、窗口管理器给的状态。
    preview_window: preview_window::PreviewWindowShell,
    /// 主窗口所在的屏幕（平台说过以后才有）：预览按它定窗口多大、原图解多大。
    screen: Option<tondo::Screen>,
    /// 最近一次显示的出错提示：收起时往下落的那一会儿还写着它。
    last_error: RefCell<String>,
    /// 状态机要放进剪贴板的，框架下次来取。
    clipboard_writes: Vec<ClipboardWrite>,
    /// 要读剪贴板里的字（终端的粘贴）：框架下次来问时交出去，读到了交给 `paste_reply`。
    clipboard_read: Option<ClipboardRead>,
    paste_reply: Option<PasteReply>,
}

type PasteReply = Box<dyn FnOnce(&mut MainShell, Option<String>)>;

impl MainShell {
    /// 控件、后台交回来的消息都从这里进状态机。
    pub(crate) fn dispatch(&mut self, message: Message) {
        // 状态机处理消息时会直接起 tokio 的活（文本建索引、读文件这些 `spawn_blocking`），要在运行时里面。
        let _runtime = self.executor.enter();
        let task = slow_ui_trace::update(&mut self.browser, message);
        self.preview_window.follow(&self.browser.preview_engine);
        self.spawn(task);
        self.listen();
    }

    /// 读剪贴板里的字，读到了交给 `reply`。同时只读一回：后要的顶掉先要的。
    pub(crate) fn read_clipboard(
        &mut self,
        read: ClipboardRead,
        reply: impl FnOnce(&mut MainShell, Option<String>) + 'static,
    ) {
        self.clipboard_read = Some(read);
        self.paste_reply = Some(Box::new(reply));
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
        let wanted = self.browser.subscription().into_streams();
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

    /// 要窗口做的事。搬到用到它的那一块（输入框、滚动区）时一个个接上。
    fn perform(&mut self, request: UiRequest) {
        match request {
            // 交到状态机的键都是控件没用掉的（[`App::shortcut`]），拿着焦点的文字控件不要它。问的那件活
            // 已经被丢掉时没人收，不用管。
            UiRequest::ReadTextFocus(reply) => {
                let _ = reply.send(TextFocus::NoText);
            }
            // 同上：交过来的键（预览窗口里的空格）搜索条的输入框没用掉，它没在打字。
            UiRequest::ReadPreviewFindFocus(reply) => {
                let _ = reply.send(false);
            }
            UiRequest::Focus {
                field: TextField::Search,
                ..
            } => self.search_focused = true,
            UiRequest::Focus {
                field: TextField::Rename,
                selection,
            } => {
                let name = &self.browser.rename_input;
                let range = match selection {
                    TextSelection::Keep => None,
                    TextSelection::All => Some(0..name.len()),
                    TextSelection::Range { start, end } => {
                        // 状态机按字素数说，输入框按字节选。
                        let bytes: Vec<usize> = name
                            .grapheme_indices(true)
                            .map(|(at, _)| at)
                            .chain([name.len()])
                            .collect();
                        Some(bytes[start]..bytes[end])
                    }
                };
                self.rename_focus = self.browser.renaming.clone().map(|path| (path, range));
            }
            UiRequest::WriteClipboard { target, text } => {
                self.clipboard_writes.push(match target {
                    ClipboardTarget::Standard => ClipboardWrite::Clipboard(Transfer::Text(text)),
                    ClipboardTarget::Primary => ClipboardWrite::Primary(text),
                });
            }
            // 问的那件活已经被丢掉时没人收，不用管。
            UiRequest::ReadClipboard { target, reply } => {
                let read = match target {
                    ClipboardTarget::Standard => ClipboardRead::Clipboard,
                    ClipboardTarget::Primary => ClipboardRead::Primary,
                };
                self.read_clipboard(read, move |_, text| {
                    let _ = reply.send(text);
                });
            }
            // 主窗口所在的屏幕：平台还没说过时量不了，丢掉回话（等的那边当没量到）。
            UiRequest::MeasureDisplay(reply) => {
                if let Some(screen) = self.screen {
                    // 等的那件活已经被丢掉时没人收。
                    let _ = reply.send(Some(bennu_preview::preview::DisplayMetrics {
                        pixels: iced::Size::new(screen.pixels.0, screen.pixels.1),
                        scale_factor: screen.scale as f32,
                    }));
                }
            }
            // 开设置这些边上的窗口前量屏幕（照屏幕大小定窗口多大）：平台还没说过时答量不到，照默认大小开。
            UiRequest::Window {
                request: WindowRequest::ReadMonitorSize(reply),
                ..
            } => {
                let size = self.screen.map(|screen| {
                    let scale = screen.scale as f32;
                    (
                        screen.pixels.0 as f32 / scale,
                        screen.pixels.1 as f32 / scale,
                    )
                });
                // 等的那件活已经被丢掉时没人收。
                let _ = reply.send(size);
            }
            UiRequest::Focus { .. }
            | UiRequest::MoveCursorToEnd(_)
            | UiRequest::ScrollTo { .. }
            | UiRequest::ScrollBy { .. } => {}
            // 窗口、量控件位置、预览这些在 Tondo 外壳里还没有对应，不做：要回话的丢掉回话，等的那边什么都不交。
            // 搬到那一块时接上。
            UiRequest::ReadFieldFocus { .. }
            | UiRequest::RevealColumns { .. }
            | UiRequest::MeasureDragTargets(_)
            | UiRequest::ReadRendererInfo(_)
            | UiRequest::OpenMainWindow { .. }
            | UiRequest::Window { .. }
            | UiRequest::Exit
            | UiRequest::Preview(_) => {}
        }
    }
}

/// 停靠栏里的预览（`bennu_preview::tondo_panel`）读的、交回的。
impl bennu_preview::tondo_panel::PreviewHost for MainShell {
    fn preview_engine(&self) -> &bennu_preview::engine::PreviewEngine {
        &self.browser.preview_engine
    }

    fn dispatch_preview(&mut self, message: bennu_preview::preview_message::PreviewMessage) {
        self.dispatch(Message::Preview(message));
    }

    fn file_icon_style(&self) -> bennu_theme::file_icons::FileIconStyle {
        self.browser.user_config().file_icon_style
    }

    fn entry_icon(&self, icon: bennu_preview::entry_icons::EntryIcon, side: f32) -> Element<Self> {
        self.pictures.entry_icon(icon, self.browser.is_dark(), side)
    }

    fn symbol(&self, symbol: bennu_theme::icons::IconSymbol) -> tondo_ui::Icon {
        self.pictures.symbol(symbol)
    }

    fn picture(&self, handle: &iced::widget::image::Handle) -> Option<tondo_ui::Image> {
        self.preview_picture(handle)
    }

    fn text_view(&self) -> bennu_preview::text_view::TextViewSettings {
        self.browser.user_config().text_preview_view
    }

    fn dark_theme(&self) -> bool {
        self.browser.is_dark()
    }

    /// 停靠栏那一格量出来的交给停靠栏；预览窗口的内容多大按窗口大小算（[`App::resized`]），不用这里的。
    fn preview_panel_sized(
        &mut self,
        surface: bennu_preview::engine::PreviewLoadSurface,
        size: bennu_preview::preview::PreviewSize,
    ) {
        match surface {
            bennu_preview::engine::PreviewLoadSurface::RightDockedPanel => {
                self.dispatch(crate::model::Message::RightDock(
                    crate::app::right_dock::RightDockMessage::PreviewMeasured(size),
                ))
            }
            bennu_preview::engine::PreviewLoadSurface::StandaloneWindow => {}
        }
    }
}

impl App for MainShell {
    /// 关了窗口马上收起；还有没做完的复制、移动就在后台做完、存好设置再退出（[`App::background_work`]）。这期间
    /// 又有人要窗口（再次启动）状态机回到开着，窗口重新出来。
    fn windows(&self) -> Vec<Window> {
        match self.browser.main_window_open() {
            true => {
                let mut main = Window::new(MAIN_WINDOW, "Bennu")
                    .fullscreen(self.browser.main_window_shows_video_fullscreen());
                // 预览窗口开着时视频在那边放，由它拿着。
                if self.browser.preview_engine.preview_window.is_none()
                    && preview_window::video_playing(self)
                {
                    main = main.keep_awake(tr!("Playing video"));
                }
                std::iter::once(main)
                    .chain(preview_window::window(self))
                    .collect()
            }
            false => Vec::new(),
        }
    }

    fn background_work(&self) -> bool {
        self.browser.working_in_background()
    }

    fn view(&self, window: WindowId) -> Element<Self> {
        match window {
            preview_window::PREVIEW_WINDOW => preview_window::view(self),
            _ => slow_ui_trace::view(|| view::main_window(self)),
        }
    }

    fn theme(&self) -> Theme {
        crate::tondo_theme::of(&self.browser)
    }

    fn zoom(&self) -> f32 {
        self.browser.interface_scale()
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

    fn clipboard_read(&mut self, _window: WindowId) -> Option<ClipboardRead> {
        self.clipboard_read.take()
    }

    fn pasted(&mut self, _window: WindowId, text: Option<String>) {
        if let Some(reply) = self.paste_reply.take() {
            reply(self, text);
        }
    }

    /// 状态机按窗口多大排分栏宽、侧栏最宽多少、一屏多少行。
    fn resized(&mut self, window: WindowId, (width, height): (u32, u32)) {
        if window == preview_window::PREVIEW_WINDOW {
            return self.preview_window_resized((width, height));
        }
        let size = iced::Size::new(width as f32, height as f32);
        self.dispatch(Message::MainWindowLaidOut(size));
    }

    /// 窗口有了、没了焦点告诉状态机：它按「现在用着哪个窗口」分键（空格、Esc 在预览窗口里是关它）。
    /// 主窗口挪到别的屏幕、屏幕变了：记下来，预览下次量屏幕时用。
    fn screen(&mut self, window: WindowId, screen: tondo::Screen) {
        if window == MAIN_WINDOW {
            self.screen = Some(screen);
        }
    }

    fn window_state(&mut self, window: WindowId, state: WindowState) {
        if window == preview_window::PREVIEW_WINDOW {
            return self.preview_window_state(state);
        }
        let was_active = self.window_state.active;
        self.window_state = state;
        let main_window = self.browser.main_window_id();
        match (was_active, state.active) {
            (false, true) => self.dispatch(Message::WindowFocused(main_window)),
            (true, false) => self.dispatch(Message::WindowUnfocused(main_window)),
            _ => {}
        }
    }

    /// 关窗口就是退出：窗口已经关了，状态机照「主窗口没了」收尾，收完 [`App::windows`] 不再报它。
    fn close(&mut self, window: WindowId) -> bool {
        if window == preview_window::PREVIEW_WINDOW {
            self.preview_window_closed();
            return true;
        }
        let main_window = self.browser.main_window_id();
        self.dispatch(Message::ApplicationWindowClosed(main_window));
        true
    }

    /// 控件没用掉的键按快捷键表办。Tab 不算用掉，框架拿它换焦点；只有地址栏下面列着补全时它是补上一条，终端拿着
    /// 键盘时它打进终端（shell 的补全）。
    fn shortcut(&mut self, _window: WindowId, key: &KeyInput) -> bool {
        let Some(pressed) = keys::key_pressed(key) else {
            return false;
        };
        // 超级输入框开着时 Tab 是补全、换模式，不是挪焦点。
        let takes_tab = self.browser.address_suggestion_keyboard_is_active()
            || self.browser.terminal_has_keyboard()
            || self.browser.super_box.is_some();
        self.dispatch(pressed);
        key.key != tondo::Key::Tab || takes_tab
    }

    /// 主窗口里按着 Ctrl 转滚轮、没有控件用掉（预览里的文档自己放大缩小）：活动窗格现在这种视图换一档疏密，和
    /// Ctrl+= / Ctrl+- 是同一组档位。iced 版只在文件区上才换；这里不知道指针在哪一块，侧栏上转也换。
    fn ctrl_wheel(&mut self, window: WindowId, _at: (f64, f64), steps: f64) -> bool {
        if window != MAIN_WINDOW {
            return false;
        }
        let pane = self.browser.active_pane_id();
        let region = match self.browser.tab().view_mode() {
            BrowserViewMode::List => ScrollbarRegion::PaneList(pane),
            BrowserViewMode::Icons => ScrollbarRegion::PaneIcons(pane),
            BrowserViewMode::Columns => ScrollbarRegion::ColumnBrowser(pane),
        };
        let delta = iced::mouse::ScrollDelta::Lines {
            x: 0.0,
            y: steps as f32,
        };
        self.dispatch(Message::ViewDensityWheel(region, delta));
        true
    }

    /// 状态机按按着的修饰键办：拖放时按着 Ctrl 复制、Alt 建链接，菜单里按着 Alt、Shift 多几项。
    fn modifiers(&mut self, _window: WindowId, held: tondo::Modifiers) -> bool {
        self.dispatch(Message::KeyboardModifiersChanged(keys::modifiers(held)));
        true
    }

    fn started(&mut self, handle: Handle<Self>) {
        self.handle = Some(handle);
        if let Some(boot) = self.boot.take() {
            self.spawn(boot);
        }
        self.listen();
    }
}
