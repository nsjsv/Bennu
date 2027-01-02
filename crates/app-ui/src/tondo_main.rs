//! 用 Tondo 跑主窗口。状态机（`FileBrowser`）
//! 就在 Tondo 的界面线程上：它交回的活（[`Task`]）放进 tokio 跑，一步步交回来按顺序处理；它要听的
//! （[`Subscription`]）每次处理完消息对一遍，同一条接着跑，没了的停掉、新的开起来。见
//! `.trellis/tasks/12-17-tondo-main-window/design.md`。

mod address;
#[cfg(test)]
mod any_size_tests;
mod archive_creation;
mod article_window;
mod batch_rename;
mod bottom_bar;
mod checksum;
mod columns;
mod compact;
mod convert;
mod convert_advanced;
mod convert_presets;
mod convert_video;
#[cfg(test)]
mod crowd_transfer_tests;
mod dialogs;
mod dock;
mod dock_actions;
mod dock_folders;
mod dock_info;
mod dock_tasks;
#[cfg(test)]
mod drag_back_tests;
mod entry_items;
mod entry_line;
mod entry_marks;
mod file_cards;
#[cfg(test)]
mod file_icon_style_tests;
mod files;
#[cfg(test)]
mod folder_change_tests;
mod gallery;
#[cfg(test)]
mod garbled_names_tests;
mod icon_grid;
#[cfg(test)]
mod jump_tests;
mod keys;
mod launcher_editor;
mod launcher_lists;
mod menu;
#[cfg(test)]
mod menu_button_costs_tests;
mod network;
mod new_folders;
mod open_with;
#[cfg(test)]
mod outline_tests;
mod over_files;
mod photo_wall;
mod preview_window;
#[cfg(test)]
mod scaling_tests;
mod search_bar;
mod search_rows;
mod secrets;
#[cfg(test)]
mod seen_places_tests;
mod shelf;
mod shortcut_help;
mod shown_item;
mod sidebar;
mod super_box;
mod tabs;
mod tag_bar;
mod tag_editor;
#[cfg(test)]
mod tag_costs_tests;
#[cfg(test)]
mod tag_tests;
mod task_strip;
mod terminal;
mod terminal_grid;
#[cfg(test)]
mod test_window;
mod thumbnails;
mod toolbar;
mod toolbar_editing;
mod trash_notice;
mod view;

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use desktop_linux::{
    file_clipboard_bytes, DesktopActivationEvent, DesktopActivationRuntime, FILE_CLIPBOARD_MIMES,
};
use futures::channel::oneshot;
use futures::StreamExt;
use tondo::{Activation, DragOrigin, Formats, KeyInput, PointerButton, Transfer};
use bennu_tondo::launch_tokens::LaunchTokens;
use bennu_tondo::Pictures;
use tondo_ui::{
    swap, App, ClipboardRead, ClipboardWrite, Element, Handle, Labels, Selection, Theme, Window,
    WindowId, WindowState, MAIN_WINDOW,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::app::toolbar::ToolbarMessage;
use crate::app::{slow_ui_trace, FileBrowser};
use crate::command_line::ApplicationLaunchRequest;
use crate::model::{Message, SearchWorkspaceSessionId};
use crate::shortcuts::{MoveStep, ShortcutAction, ShortcutTarget};
use crate::startup_rendering::StartupRendering;
use crate::task::{Action, Task};
use crate::ui_request::{ClipboardFormatRead, ClipboardTarget, TextSelection, UiRequest};

const APP_ID: &str = "bennu";

/// 窗口都关了以后，还在读盘的线程最多等这么久。要写完的都已经等过了，剩下的读出来也没人看；平时几十毫秒就收完，
/// 断了的网络盘却永远读不回来，一直等着进程就退不掉。
const CLOSING_GRACE: Duration = Duration::from_secs(1);

pub(crate) fn run(
    application_launch_request: ApplicationLaunchRequest,
    file_manager_activation: Option<Arc<DesktopActivationRuntime>>,
    initial_desktop_activation: Option<DesktopActivationEvent>,
    startup_rendering: StartupRendering,
) -> Result<(), tondo_linux::RunError> {
    let executor = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("bennu-tasks")
        .build()
        .expect("建 tokio 运行时只在系统资源耗尽时失败，那样也开不了窗口");
    let executor = Arc::new(executor);
    // 状态机建起来时就可能起 tokio 的活。
    let runtime = executor.enter();
    let (browser, boot) = FileBrowser::boot_for_tondo(
        application_launch_request,
        file_manager_activation,
        initial_desktop_activation,
        startup_rendering,
    );
    drop(runtime);
    let shell = MainShell {
        browser,
        executor: Arc::clone(&executor),
        handle: None,
        boot: Some(boot),
        listening: HashMap::new(),
        pictures: Pictures::default(),
        window_state: WindowState::default(),
        focus_reported: false,
        search_focused: false,
        search_requests: 0,
        files_over: None,
        activation: None,
        rename_focus: None,
        filter_panel: None,
        thumbnails: RefCell::default(),
        preview_window: preview_window::PreviewWindowShell::default(),
        articles: Vec::new(),
        screen: None,
        last_notice: RefCell::default(),
        clipboard_writes: Vec::new(),
        clipboard_read: None,
        paste_reply: None,
        format_reply: None,
        keyboard_menu: false,
        key_instead: None,
        content_keyboard: false,
        launch_tokens: LaunchTokens::default(),
    };
    let ended = tondo_linux::run(Box::new(tondo_ui::Runtime::new(shell)), APP_ID);
    Arc::into_inner(executor)
        .expect("另一份在外壳手里，外壳已经跟着窗口没了")
        .shutdown_timeout(CLOSING_GRACE);
    ended
}

pub(crate) struct MainShell {
    pub(crate) browser: FileBrowser,
    executor: Arc<tokio::runtime::Runtime>,
    handle: Option<Handle<MainShell>>,
    /// 启动时的活：界面线程开始跑、有了句柄才能交回结果，那时再放出去。
    boot: Option<Task<Message>>,
    /// 正在听的：编号是 [`crate::subscription::Subscription`] 认的那个。
    listening: HashMap<u64, tokio::task::AbortHandle>,
    pictures: Pictures,
    /// 窗口管理器说的：最大化没有、能做什么（自己画的窗口按钮照它）。
    window_state: WindowState,
    /// 上次告诉状态机的主窗口焦点。
    focus_reported: bool,
    /// 搜索框拿着键盘焦点：这时文件列表不要焦点（快捷键、Ctrl+F 把焦点给搜索框）。
    search_focused: bool,
    /// 按过几次搜索的快捷键：光标已经在搜索框里时再按，里面的字又全选上。
    search_requests: u64,
    /// 正在主窗口里拖着文件，是谁拖的。
    files_over: Option<DragOrigin>,
    /// 最近一次要把主窗口提到前面（再次启动、别的窗口里叫它）。
    activation: Option<Activation>,
    /// 状态机要改名框拿焦点了（开始改名时说），拿到时选中哪一段（字节）。记着是哪个文件的：换了一个改名，
    /// 等状态机再说一次才给焦点，不拿上一个的选法。
    rename_focus: Option<(PathBuf, Range<usize>)>,
    /// 搜索筛选条上开着的要打字的小面板，和它是哪一次搜索的：换了一次搜索就不再开着。
    filter_panel: Option<(SearchWorkspaceSessionId, search_bar::FilterPanel)>,
    /// 解好的缩略图：画界面时（只借用）发现缺了才去解，所以在 `RefCell` 里。
    thumbnails: RefCell<bennu_tondo::thumbnails::Thumbnails>,
    /// 预览里正在看的图换成的 Tondo 的图。
    /// 打开方式里的程序图标换成的 Tondo 的图。
    /// 空格开的预览窗口：要它改成多大、窗口管理器给的状态。
    preview_window: preview_window::PreviewWindowShell,
    /// 开着的编辑窗口。
    articles: Vec<article_window::Article>,
    /// 主窗口所在的屏幕（平台说过以后才有）：预览按它定窗口多大、原图解多大。
    screen: Option<tondo::Screen>,
    /// 窗口底下最近浮出来的那一句和旁边的按钮：收起时往下落的那一会儿还写着它。
    last_notice: RefCell<(String, String)>,
    /// 状态机要放进剪贴板的，框架下次来取。
    clipboard_writes: Vec<ClipboardWrite>,
    /// 要读剪贴板里的字（终端的粘贴）：框架下次来问时交出去，读到了交给 `paste_reply`。
    clipboard_read: Option<ClipboardRead>,
    paste_reply: Option<PasteReply>,
    /// 粘贴到文件夹里读的剪贴板，读到了交给它。
    format_reply: Option<oneshot::Sender<ClipboardFormatRead>>,
    /// 要对着选中的项开右键菜单：框架下次来问时交出去。
    keyboard_menu: bool,
    /// 字母当方向键用时换成的那个键，等框架来取。
    key_instead: Option<KeyInput>,
    /// 要把键盘交给预览内容，还没交。
    content_keyboard: bool,
    launch_tokens: LaunchTokens,
}

type PasteReply = Box<dyn FnOnce(&mut MainShell, Option<String>)>;

/// 一个窗口里现在是什么。
enum Shown {
    Main,
    Preview,
    Article,
}

impl MainShell {
    fn shown_in(&self, window: WindowId) -> Shown {
        match window {
            MAIN_WINDOW => Shown::Main,
            _ if self.shows_article(window) => Shown::Article,
            _ => Shown::Preview,
        }
    }

    /// 控件、后台交回来的消息都从这里进状态机。
    pub(crate) fn dispatch(&mut self, message: Message) {
        // 状态机处理消息时会直接起 tokio 的活（文本建索引、读文件这些 `spawn_blocking`），要在运行时里面。
        let _runtime = self.executor.enter();
        let task = slow_ui_trace::update(&mut self.browser, message);
        self.preview_window.follow(&self.browser.preview_engine);
        self.pictures
            .system_icons
            .follow(self.browser.icon_theme_in_use());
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

    /// 起拖：拖着的路径后台先备着，放下时多半就有了。
    fn drag_out(&mut self, begin: impl FnOnce(&mut FileBrowser) -> Transfer) -> Transfer {
        let dragged = begin(&mut self.browser);
        let paths = self.browser.dragged_paths();
        self.executor.spawn_blocking(move || {
            paths.prepared();
        });
        dragged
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

    /// 搜索框里按 ↓：键盘交给文件区，还没选着东西就选上头一个。没有结果就还在框里。
    fn enter_files_from_search(&mut self) {
        let pane = self.browser.active_pane_id();
        let tab = self.browser.pane_tab(pane);
        if tab.entries.is_empty() {
            return;
        }
        let nothing_chosen = tab.selected.is_none();
        self.search_focused = false;
        self.dispatch(Message::SearchInputFocusChanged(false));
        if nothing_chosen {
            let choose = files::chosen(move |items| Message::ListSelectionChosen(pane, items));
            choose(self, Selection::only(0));
        }
    }

    /// 要窗口做的事。搬到用到它的那一块（输入框、滚动区）时一个个接上。
    fn perform(&mut self, request: UiRequest) {
        match request {
            UiRequest::FocusSearch => {
                self.search_focused = true;
                self.search_requests += 1;
            }
            UiRequest::FocusRename(selection) => {
                let name = &self.browser.rename_input;
                let range = match selection {
                    TextSelection::All => 0..name.len(),
                    TextSelection::Range { start, end } => {
                        // 状态机按字素数说，输入框按字节选。
                        let bytes: Vec<usize> = name
                            .grapheme_indices(true)
                            .map(|(at, _)| at)
                            .chain([name.len()])
                            .collect();
                        bytes[start]..bytes[end]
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
            UiRequest::CopyFiles(batch) => {
                let mimes = FILE_CLIPBOARD_MIMES.map(str::to_owned).to_vec();
                let formats = Formats::new(mimes, move |mime| {
                    file_clipboard_bytes(batch.selection(), mime)
                });
                self.clipboard_writes
                    .push(ClipboardWrite::Clipboard(Transfer::Formats(formats)));
            }
            UiRequest::ReadClipboardFormat { wanted, reply } => {
                self.clipboard_read = Some(ClipboardRead::Format(wanted));
                self.format_reply = Some(reply);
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
                        pixels: bennu_ui_types::Size::new(screen.pixels.0, screen.pixels.1),
                        scale_factor: screen.scale as f32,
                    }));
                }
            }
            UiRequest::ReadScreen(reply) => {
                // 等的那件活已经被丢掉时没人收。
                let _ = reply.send(self.screen);
            }
            UiRequest::FocusMainWindow { token } => {
                self.activation = Some(Activation::new(token));
            }
            UiRequest::OpenContextMenu => self.keyboard_menu = true,
            UiRequest::MoveInFiles(movement) => match self.search_focused {
                true if movement.step == MoveStep::Down => self.enter_files_from_search(),
                // 光标在搜索框里：别的方向键不挪文件。
                true => {}
                false => self.key_instead = Some(keys::moving(movement)),
            },
            // 窗口管理器只认刚点过、按过键的那个连接要的令牌：小窗口有自己的连接，在那里点的由它去要。
            UiRequest::LaunchToken(reply) => match self.browser.focused_side_windows() {
                Some(windows) => windows.ask_launch_token(reply),
                None => self.launch_tokens.ask(reply),
            },
            UiRequest::EditArticles { paths, token } => self.open_articles(paths, token),
            UiRequest::FocusPreviewWindow => self.preview_window.focus(),
            UiRequest::FocusPreviewContent => self.content_keyboard = true,
        }
    }
}

impl crate::incoming_question_view::QuestionHost for MainShell {
    fn pictures(&self) -> &bennu_tondo::Pictures {
        &self.pictures
    }

    fn answer_question(&mut self, answer: Message) {
        self.dispatch(answer);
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

    fn thumbnail(&self, handle: &bennu_ui_types::image::Handle) -> Option<tondo_ui::Image> {
        let placeholder = self.picture(handle);
        self.thumbnails.borrow_mut().let_go(handle);
        placeholder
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
            bennu_preview::engine::PreviewLoadSurface::MainWindow => {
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
    /// 又有人要窗口（再次启动）状态机回到开着，窗口重新出来。编辑窗口不跟着主窗口关：里面可能有没存的字。
    fn windows(&self) -> Vec<Window> {
        let mut windows = match self.browser.main_window_open() {
            true => {
                // 导出给设置这些窗口（另一个界面线程、另一个连接）当父窗口。
                let mut main = Window::new(MAIN_WINDOW, "Bennu")
                    .backdrop(self.browser.user_config().window_transparency.backdrop())
                    .fullscreen(self.browser.main_window_shows_video_fullscreen())
                    .export();
                main.activation = self.activation.clone();
                main.icon = self.browser.window_icon();
                // 预览窗口开着时视频在那边放，由它拿着。
                if preview_window::content_window(self) == MAIN_WINDOW
                    && preview_window::video_playing(self)
                {
                    main = main.keep_awake(tr!("Playing video"));
                }
                std::iter::once(main)
                    .chain(preview_window::window(self))
                    .collect()
            }
            false => Vec::new(),
        };
        windows.extend(self.articles.iter().map(|article| article.window(self)));
        windows
    }

    fn background_work(&self) -> bool {
        self.browser.working_in_background()
    }

    fn view(&self, window: WindowId) -> Element<Self> {
        if window == MAIN_WINDOW {
            return slow_ui_trace::view(|| view::main_window(self));
        }
        // 预览换成编辑器还是这个窗口：从一个淡到另一个。
        let article = self.articles.iter().find(|open| open.window_id() == window);
        let content = match article {
            Some(article) => article_window::view(self, article).key("编辑"),
            None => preview_window::view(self).key("预览"),
        };
        swap(content).into()
    }

    fn theme(&self) -> Theme {
        crate::tondo_theme::of(&self.browser)
    }

    fn zoom(&self) -> f32 {
        self.browser.interface_scale()
    }

    fn animations(&self) -> bool {
        self.browser.user_config().animations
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

    fn launches(&self) -> Vec<u64> {
        self.launch_tokens.waiting()
    }

    fn launch_token(&mut self, id: u64, token: Option<String>) {
        self.launch_tokens.arrived(id, token);
    }

    fn clipboard_read(&mut self, _window: WindowId) -> Option<ClipboardRead> {
        self.clipboard_read.take()
    }

    fn pasted(&mut self, _window: WindowId, text: Option<String>) {
        if let Some(reply) = self.paste_reply.take() {
            reply(self, text);
        }
    }

    fn take_keyboard(&mut self, window: WindowId) -> bool {
        window == preview_window::content_window(self)
            && std::mem::take(&mut self.content_keyboard)
    }

    /// 放着视频的窗口能用显卡画就用：转颜色、缩放一秒几十遍，CPU 画要多花一个核。暂停了还算，接着放时不用再换。
    /// 别的窗口照设置里的「显卡加速」。
    fn rendering(&self, window: WindowId) -> tondo_ui::Rendering {
        let shows_video = window == preview_window::content_window(self)
            && self.browser.preview_engine.video_preview.is_some();
        match shows_video {
            true => {
                let gpu_works = self.browser.startup_rendering_backend().gpu_works();
                bennu_tondo::GpuUse::Always.rendering(gpu_works)
            }
            false => self.browser.interface_rendering(),
        }
    }

    fn keyboard_menu(&mut self, _window: WindowId) -> bool {
        std::mem::take(&mut self.keyboard_menu)
    }

    fn key_instead(&mut self, window: WindowId) -> Option<KeyInput> {
        self.key_instead.take_if(|_| window == MAIN_WINDOW)
    }

    fn pasted_format(&mut self, _window: WindowId, read: ClipboardFormatRead) {
        if let Some(reply) = self.format_reply.take() {
            // 等的那件活已经被丢掉时没人收。
            let _ = reply.send(read);
        }
    }

    /// 状态机按窗口多大排分栏宽、侧栏最宽多少、一屏多少行。
    fn resized(&mut self, window: WindowId, (width, height): (u32, u32)) {
        match self.shown_in(window) {
            Shown::Main => {}
            Shown::Preview => return self.preview_window_resized((width, height)),
            // 大小只有框架自己排版要用。
            Shown::Article => return,
        }
        let size = bennu_ui_types::Size::new(width as f32, height as f32);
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
        match self.shown_in(window) {
            Shown::Main => {}
            Shown::Preview => return self.preview_window_state(state),
            Shown::Article => return self.article_window_state(window, state),
        }
        // 不拿 `window_state` 里上一份比：它开头的默认值就是「用着」，头一回报「用着、平铺着」时会漏掉。
        let was_active = std::mem::replace(&mut self.focus_reported, state.active);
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
        match self.shown_in(window) {
            Shown::Main => {}
            Shown::Preview => {
                self.preview_window_closed();
                return true;
            }
            Shown::Article => {
                self.leave_article(window);
                return true;
            }
        }
        let main_window = self.browser.main_window_id();
        self.dispatch(Message::ApplicationWindowClosed(main_window));
        true
    }

    /// 控件没用掉的键按快捷键表办。Tab 不算用掉，框架拿它换焦点；只有地址栏下面列着补全时它是补上一条，终端拿着
    /// 键盘时它打进终端（shell 的补全）。
    fn shortcut(&mut self, window: WindowId, key: &KeyInput) -> bool {
        match self.shown_in(window) {
            Shown::Main => {}
            Shown::Preview if self.edits_previewed_article(key) => return true,
            Shown::Preview => {}
            Shown::Article => return self.article_key(window, key),
        }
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

    /// 主窗口上任何地方按下左键（收起提示条、关掉没固定的预览窗口，见 `handle_main_window_pressed`）；鼠标侧键是
    /// 后退、前进，对话框开着时不走。
    fn pressed(&mut self, window: WindowId, button: PointerButton) -> bool {
        if window != MAIN_WINDOW {
            return false;
        }
        let navigate =
            |action| Message::Toolbar(ToolbarMessage::Pressed(ShortcutTarget::Builtin(action)));
        let message = match button {
            PointerButton::Primary => Message::MainWindowPressed,
            PointerButton::Back if !self.browser.main_window_dialog_is_open() => {
                navigate(ShortcutAction::NavigateBack)
            }
            PointerButton::Forward if !self.browser.main_window_dialog_is_open() => {
                navigate(ShortcutAction::NavigateForward)
            }
            PointerButton::Back
            | PointerButton::Forward
            | PointerButton::Middle
            | PointerButton::Secondary
            | PointerButton::Other => return false,
        };
        self.dispatch(message);
        true
    }

    /// 主窗口导出了：设置这些窗口挂在它下面，下次交快照时带过去（已经开着的跟着挂上）。
    fn exported(&mut self, window: WindowId, parent: tondo::Parent) {
        if window == MAIN_WINDOW {
            self.browser.main_window_export = Some(parent);
            self.browser.sync_tondo_windows();
        }
    }

    /// 状态机按按着的修饰键办：拖放时按着 Ctrl 复制、Alt 建链接，菜单里按着 Alt、Shift 多几项。
    fn modifiers(&mut self, _window: WindowId, held: tondo::Modifiers) -> bool {
        self.dispatch(Message::KeyboardModifiersChanged(keys::modifiers(held)));
        true
    }

    fn dragged_in(
        &mut self,
        window: WindowId,
        dragged: Option<(tondo::TransferKinds, DragOrigin)>,
    ) {
        if window == MAIN_WINDOW {
            let files = dragged.filter(|(offered, _)| offered.files);
            self.files_over = files.map(|(_, origin)| origin);
        }
    }

    fn started(&mut self, handle: Handle<Self>) {
        self.pictures.system_icons.fetch_on(
            self.executor.handle().clone(),
            handle.clone(),
            |shell| &mut shell.pictures.system_icons,
            |shell| shell.dispatch(Message::IconThemeWanted),
        );
        self.handle = Some(handle);
        if let Some(boot) = self.boot.take() {
            self.spawn(boot);
        }
        self.listen();
    }
}
