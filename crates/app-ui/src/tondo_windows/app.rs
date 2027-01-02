//! 界面线程上的 Tondo 应用：状态是主窗口交来的快照，操作造主窗口的 [`Message`] 送回去。开着哪些窗口照快照报，
//! 窗口管理器要关、按 Esc 都只告诉主窗口，等它交来的快照里没有了才关。

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use bennu_tondo::launch_tokens::LaunchTokens;
use bennu_tondo::thumbnails::decode;
use tokio::sync::mpsc;
use tondo::{Key, KeyInput, Modifiers, WindowState};
use tondo_ui::{
    column, dialog, drag_window, row, space, split_button, tooltip, window_button, Activation,
    Align, App, Edges, Element, Handle, Labels, TextInput, Theme, Window, WindowButton, WindowId,
};

use super::page::{field_line, FIELD_GAP};
use super::pictures::Pictures;
use super::settings::SettingsSnapshot;
use super::{Link, WindowsSnapshot};
use crate::app::tags::{TagMessage, TagNamingTarget};
use crate::incoming_question_view::{incoming_question, QuestionHost, QUESTION_WIDTH};
use crate::model::{FileAreaMenuItem, Message, SearchPathEntryKind};
use crate::shortcuts::KeyPress;

/// 一个 Tondo 窗口。窗口号就是它在这里的序号。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SideWindow {
    Settings,
    Properties,
    /// 「选择图标」：给文件夹、启动器、工具栏按钮挑的都是它。
    IconPicker,
    LocalSend,
    SendToPhone,
}

impl SideWindow {
    pub(super) const ALL: [Self; 5] = [
        Self::Settings,
        Self::Properties,
        Self::IconPicker,
        Self::LocalSend,
        Self::SendToPhone,
    ];

    pub(crate) fn id(self) -> WindowId {
        self as WindowId
    }

    fn of(id: WindowId) -> Option<Self> {
        Self::ALL.into_iter().find(|window| window.id() == id)
    }
}

pub(crate) struct WindowsApp {
    pub(super) snapshot: WindowsSnapshot,
    messages: mpsc::UnboundedSender<Message>,
    link: Arc<Mutex<Link>>,
    /// 主程序的运行时：系统图标在它上面找、解。
    executor: tokio::runtime::Handle,
    /// 主窗口丢掉了界面线程：所有窗口都关，线程退出。
    closing: bool,
    /// 主窗口那边又要打开已经开着的窗口时，把它提到前面。
    activations: Vec<(SideWindow, Activation)>,
    /// 窗口管理器给设置窗口的状态：平铺、最大化、全屏时大小是布局定的，不算用户拖的。
    settings_state: WindowState,
    /// 拿着系统焦点的那个窗口：变了才告诉主窗口。
    focused: Option<SideWindow>,
    /// 最后拿过系统焦点的那个：盖在最上面。
    front: Option<SideWindow>,
    pub(super) pictures: Pictures,
    pub(super) launch_tokens: LaunchTokens,
    /// 正在打字的那个输入框和它里面的字：以这里为准，主窗口那边的快照还没跟上时接着打字不会拿旧的值拼。
    typing: Option<(InputField, String)>,
    /// 设置里搜的。
    pub(super) settings_search: SettingsSearch,
    /// 右键菜单那一页里正往横按钮那排拖着的一项。
    pub(super) lifted_button: Option<LiftedButton>,
}

/// 设置窗口的搜索框：打的字，光标在不在里面。关了窗口就空了。
#[derive(Default)]
pub(super) struct SettingsSearch {
    pub(super) words: String,
    pub(super) focused: bool,
}

/// 拖着的一项：从菜单里拖起、要放到最上面当横按钮的，或者本来就在上面的。
pub(super) struct LiftedButton {
    pub(super) item: FileAreaMenuItem,
    /// 拖到了离那一排左上角多远（逻辑像素）；没在那一排上面时没有。
    pub(super) over: Option<(f32, f32)>,
}

/// 各窗口里的输入框。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum InputField {
    StartupDirectory,
    PreviewExtension(usize),
    PreviewSizeLimit(usize),
    PreviewExpandLevels,
    SearchPath(SearchPathEntryKind),
    TransferPin,
    TransferPort,
    ReceiveDirectory,
    DeviceAlias,
    /// 收藏的设备（按指纹认）的名字。
    FavoriteAlias(String),
    ActionName,
    ActionOtherTypes,
    NoticeTitle,
    NoticeBody,
    /// 动作第几步的文件夹、命令。
    StepText(usize),
    /// 发给这台设备（按指纹认）要输的 PIN。
    DevicePin(String),
    /// LocalSend 窗口里要发的文字。
    SendText,
    /// 「按 IP 添加」的名字、IP、端口。
    AddressName,
    AddressIp,
    AddressPort,
    /// 设置里给标签打名字。
    TagName(TagNamingTarget),
    /// 「选择图标」里搜图标。
    IconSearch,
}

impl InputField {
    /// 焦点离开它时要告诉主窗口的：就地打名字的，点了别处就照打好的办。
    fn left(&self) -> Option<Message> {
        let Self::TagName(target) = self else {
            return None;
        };
        Some(Message::Tags(TagMessage::NamingLeft(target.clone())))
    }
}

impl WindowsApp {
    pub(super) fn new(
        snapshot: WindowsSnapshot,
        messages: mpsc::UnboundedSender<Message>,
        link: Arc<Mutex<Link>>,
        executor: tokio::runtime::Handle,
    ) -> Self {
        let mut pictures = Pictures::default();
        pictures.learn(&snapshot);
        Self {
            // 头一个开的就是它（从启动器、工具栏里挑图标）时，也和后来才开的（[`Self::show`]）一样一开就能打字搜。
            typing: (snapshot.contents.icon_picker.as_ref())
                .map(|_| (InputField::IconSearch, String::new())),
            snapshot,
            messages,
            link,
            executor,
            closing: false,
            activations: Vec::new(),
            settings_state: WindowState::default(),
            focused: None,
            front: None,
            pictures,
            launch_tokens: LaunchTokens::default(),
            settings_search: SettingsSearch::default(),
            lifted_button: None,
        }
    }

    /// 在后台解 `path` 这张缩略图，解好了交回界面线程。
    pub(super) fn decode_apart(
        &self,
        path: PathBuf,
        decoded: impl FnOnce(&mut Self, Option<tondo::Image>) + Send + 'static,
    ) {
        let link = self.link.lock().expect("拿着锁时不会出错，见 `started`");
        let handle = link.handle.clone().expect("画界面时框架已经开始跑了");
        self.executor.spawn_blocking(move || {
            let image = decode(&path);
            handle.update(move |app| decoded(app, image));
        });
    }

    pub(super) fn show(&mut self, snapshot: WindowsSnapshot) {
        self.pictures.learn(&snapshot);
        // 收掉的窗口不一定再报失焦，同一个窗口再开时要能重新报。
        self.focused = self.focused.filter(|window| snapshot.open.contains(window));
        // 「选择图标」一开就能打字搜；换成给别的挑时也从空的搜起。
        let opening = |snapshot: &WindowsSnapshot| {
            let picker = snapshot.contents.icon_picker.as_ref();
            picker.map(|picker| picker.opening)
        };
        let opened = opening(&snapshot);
        if opened.is_some() && opened != opening(&self.snapshot) {
            self.typing = Some((InputField::IconSearch, String::new()));
        }
        let menu_laid_out = |snapshot: &WindowsSnapshot| {
            let settings = snapshot.contents.settings.as_ref();
            settings.and_then(SettingsSnapshot::menu_laid_out)
        };
        if menu_laid_out(&snapshot) != menu_laid_out(&self.snapshot) {
            // 拖到一半那一页收掉了，不会再报松手。
            self.lifted_button = None;
        }
        if snapshot.contents.settings.is_none() {
            self.settings_search = SettingsSearch::default();
        }
        self.snapshot = snapshot;
        // 名字交了、不要了，框就收掉，不会再报失焦：草稿跟着丢，下次打开不带着上次的字。
        let settings = self.snapshot.contents.settings.as_ref();
        let named = settings.and_then(SettingsSnapshot::tag_named);
        self.typing.take_if(
            |(field, _)| matches!(field, InputField::TagName(target) if Some(&*target) != named),
        );
    }

    pub(super) fn raise(&mut self, window: SideWindow) {
        self.activations.retain(|(each, _)| *each != window);
        self.activations.push((window, Activation::new(None)));
    }

    pub(super) fn close_all(&mut self) {
        self.closing = true;
    }

    /// 交给主窗口处理；主窗口已经没了（程序在退出）就算了。
    pub(super) fn send(&self, message: Message) {
        let _ = self.messages.send(message);
    }

    /// 正打着字的那一步换了位置：草稿跟着它走。
    pub(super) fn typing_moved(&mut self, from: InputField, to: InputField) {
        if let Some((typing, _)) = &mut self.typing {
            if *typing == from {
                *typing = to;
            }
        }
    }

    /// 一个输入框：正在打字时显示自己的草稿，不然显示主窗口那边的 `value`。改了发 `changed`，回车发
    /// `submit`。
    pub(super) fn input(
        &self,
        field: InputField,
        value: &str,
        placeholder: String,
        changed: impl Fn(String) -> Message + 'static,
        submit: Option<Message>,
    ) -> TextInput<Self> {
        let input = self.typed(tondo_ui::text_input, field, value, placeholder, changed);
        match submit {
            Some(submit) => input.on_submit(move |app: &mut WindowsApp| app.send(submit.clone())),
            None => input,
        }
    }

    /// 多行的输入框（要发的文字）：和 [`Self::input`] 一样以草稿为准，回车是换行。
    pub(super) fn area(
        &self,
        field: InputField,
        value: &str,
        placeholder: String,
        changed: impl Fn(String) -> Message + 'static,
    ) -> TextInput<Self> {
        self.typed(tondo_ui::text_area, field, value, placeholder, changed)
    }

    fn typed(
        &self,
        make: fn(String) -> TextInput<Self>,
        field: InputField,
        value: &str,
        placeholder: String,
        changed: impl Fn(String) -> Message + 'static,
    ) -> TextInput<Self> {
        let typing = self
            .typing
            .as_ref()
            .filter(|(typing, _)| *typing == field)
            .map(|(_, text)| text.as_str());
        let shown = typing.unwrap_or(value).to_owned();
        let focused_field = field.clone();
        make(shown.clone())
            .placeholder(placeholder)
            .focused(typing.is_some())
            .on_focus(move |app: &mut WindowsApp, focused| {
                app.typing = focused.then(|| (focused_field.clone(), shown.clone()));
                if let (false, Some(left)) = (focused, focused_field.left()) {
                    app.send(left);
                }
            })
            .on_change(move |app: &mut WindowsApp, text| {
                app.typing = Some((field.clone(), text.clone()));
                app.send(changed(text));
            })
            .width(tondo_ui::fill())
    }

    /// 改了要回车才生效的框（端口、设备名）：改过没交时后面多一个「确定」，点它和回车一样；它像果冻一样从框的
    /// 尾巴上扯下来，交了被框吞回去。`trailing` 是跟在后面的按钮（选目录、删掉）。
    pub(super) fn entry(
        &self,
        field: TextInput<Self>,
        dirty: bool,
        submit: Message,
        trailing: Vec<Element<Self>>,
    ) -> Element<Self> {
        let confirm = split_button(tr!("OK"), dirty)
            .on_press(move |app: &mut WindowsApp| app.send(submit.clone()))
            .gap(FIELD_GAP);
        // 确定按钮带着自己前面的间距一起扯出来、吞回去：框边跟着让，不先跳一下。
        let field = row(vec![field.into(), confirm.into()])
            .align(Align::Center)
            .width(tondo_ui::fill());
        field_line(field.into(), trailing)
    }

    /// 别人发来的、要先答的一问，画在最上面那个窗口里：最后拿过焦点的，它关了、还没有哪个拿过就是最后一个。
    fn question(&self, window: WindowId) -> Element<Self> {
        let open = &self.snapshot.open;
        let front = self.front.filter(|front| open.contains(front));
        let front = front.or(open.last().copied()).map(SideWindow::id);
        let asked = self.snapshot.question.as_ref();
        let Some(question) = asked.filter(|_| front == Some(window)) else {
            return dialog(None).into();
        };
        let dismissal = Message::Transfer(question.dismissal());
        dialog(Some(incoming_question(self, question)))
            .width(QUESTION_WIDTH)
            .on_dismiss(move |app: &mut WindowsApp| app.send(dismissal.clone()))
            .into()
    }

    /// 一个窗口：挂在主窗口下面，提到前面过的带上最近那一次。
    fn window(
        &self,
        which: SideWindow,
        title: String,
        size: (u32, u32),
        min_size: (u32, u32),
    ) -> Window {
        let mut window = Window::new(which.id(), title).backdrop(self.snapshot.backdrop);
        window.size = size;
        window.min_size = min_size;
        window.parent = self.snapshot.parent.clone();
        window.icon = self.snapshot.icon.clone();
        window.activation = self
            .activations
            .iter()
            .find(|(each, _)| *each == which)
            .map(|(_, activation)| activation.clone());
        window
    }
}

impl QuestionHost for WindowsApp {
    fn pictures(&self) -> &bennu_tondo::Pictures {
        &self.pictures.icons
    }

    fn answer_question(&mut self, answer: Message) {
        self.send(answer);
    }
}

/// Ctrl+F。
fn finds(key: &KeyInput) -> bool {
    let only_ctrl = Modifiers {
        ctrl: true,
        ..Modifiers::default()
    };
    key.modifiers == only_ctrl && key.text.as_deref() == Some("f")
}

/// 窗口顶上那一条（标题、关闭按钮，拖它挪窗口）多高、关闭按钮离窗口边多远（左右一样）。
pub(super) const HEADER_HEIGHT: f32 = 56.0;
pub(super) const CLOSE_INSET: f32 = 12.0;

pub(super) fn close_button() -> Element<WindowsApp> {
    tooltip(window_button(WindowButton::Close), tr!("Close")).into()
}

/// 窗口顶上一条：左边 `heading`，右边 `trailing` 几个按钮，离左右窗口边各 `left`、`right`；拖它挪窗口。
pub(super) fn header_row(
    heading: Element<WindowsApp>,
    trailing: Vec<Element<WindowsApp>>,
    left: f32,
    right: f32,
) -> Element<WindowsApp> {
    let mut bar = vec![heading, space(tondo_ui::fill(), 0).into()];
    bar.extend(trailing);
    drag_window(
        tondo_ui::row(bar)
            .align(Align::Center)
            .gap(4.0)
            .padding(Edges {
                left,
                right,
                ..Edges::ZERO
            })
            .width(tondo_ui::fill())
            .height(HEADER_HEIGHT),
    )
    .into()
}

impl App for WindowsApp {
    fn windows(&self) -> Vec<Window> {
        if self.closing {
            return Vec::new();
        }
        let contents = &self.snapshot.contents;
        let mut windows = Vec::new();
        if let Some(settings) = &contents.settings {
            windows.push(self.window(
                SideWindow::Settings,
                tr!("Settings - Bennu"),
                settings.size,
                super::settings::MIN_SIZE,
            ));
        }
        if contents.properties.is_some() {
            windows.push(self.window(
                SideWindow::Properties,
                tr!("Properties - Bennu"),
                super::properties::DEFAULT_SIZE,
                super::properties::MIN_SIZE,
            ));
        }
        if contents.icon_picker.is_some() {
            windows.push(self.window(
                SideWindow::IconPicker,
                tr!("Choose an Icon - Bennu"),
                super::icon_picker::DEFAULT_SIZE,
                super::icon_picker::MIN_SIZE,
            ));
        }
        if contents.local_send.is_some() {
            windows.push(self.window(
                SideWindow::LocalSend,
                tr!("LocalSend - Bennu"),
                super::local_send::DEFAULT_SIZE,
                super::local_send::MIN_SIZE,
            ));
        }
        if contents.send_to_phone.is_some() {
            windows.push(self.window(
                SideWindow::SendToPhone,
                tr!("Send to Phone - Bennu"),
                super::send_to_phone::DEFAULT_SIZE,
                super::send_to_phone::MIN_SIZE,
            ));
        }
        windows
    }

    fn view(&self, window: WindowId) -> Element<Self> {
        let contents = &self.snapshot.contents;
        let shown = match SideWindow::of(window) {
            Some(SideWindow::Settings) => contents.settings.as_ref().map(|each| each.view(self)),
            Some(SideWindow::Properties) => {
                contents.properties.as_ref().map(|each| each.view(self))
            }
            Some(SideWindow::IconPicker) => {
                let picker = contents.icon_picker.as_ref();
                picker.map(|picker| super::icon_picker::view(picker, self))
            }
            Some(SideWindow::LocalSend) => contents.local_send.as_ref().map(|each| each.view(self)),
            Some(SideWindow::SendToPhone) => {
                contents.send_to_phone.as_ref().map(|each| each.view(self))
            }
            None => None,
        };
        // 主窗口刚交来的快照里已经没有这个窗口：平台马上收掉它。
        let shown = shown.unwrap_or_else(|| space(0, 0).into());
        column![shown, self.question(window)].into()
    }

    fn rendering(&self, _window: WindowId) -> tondo_ui::Rendering {
        self.snapshot.rendering
    }

    /// 框架自己画、读屏念的字（输入框的右键菜单、后缀小块上的 ×）跟着界面语言。
    fn labels(&self) -> Labels {
        Labels {
            cut: tr!("Cut"),
            copy: tr!("Copy"),
            paste: tr!("Paste"),
            select_all: tr!("Select All"),
            remove: tr!("Remove"),
        }
    }

    fn launches(&self) -> Vec<u64> {
        self.launch_tokens.waiting()
    }

    fn launch_token(&mut self, id: u64, token: Option<String>) {
        self.launch_tokens.arrived(id, token);
    }

    /// 跟着主窗口的「界面字号」放大：字、图标、间距一起大。
    fn zoom(&self) -> f32 {
        self.snapshot.zoom
    }

    fn animations(&self) -> bool {
        self.snapshot.animations
    }

    fn window_state(&mut self, window: WindowId, state: WindowState) {
        let Some(window) = SideWindow::of(window) else {
            return;
        };
        if window == SideWindow::Settings {
            self.settings_state = state;
        }
        // 主窗口按它认人在不在本程序这儿（在后台才发通知）。
        match (self.focused == Some(window), state.active) {
            (false, true) => {
                self.focused = Some(window);
                self.front = Some(window);
                self.send(Message::SideWindowFocused(window));
            }
            (true, false) => {
                self.focused = None;
                self.send(Message::SideWindowUnfocused(window));
            }
            _ => {}
        }
    }

    /// 用户拖的设置窗口大小告诉主窗口，关的时候记下来；平铺、最大化、全屏时是布局定的，不算。
    fn resized(&mut self, window: WindowId, size: (u32, u32)) {
        let state = self.settings_state;
        if SideWindow::of(window) == Some(SideWindow::Settings)
            && !(state.tiled || state.maximized || state.fullscreen)
        {
            self.send(Message::SettingsWindowResized(size));
        }
    }

    fn theme(&self) -> Theme {
        self.snapshot.theme
    }

    /// 窗口管理器的关闭、窗口里的关闭按钮：告诉主窗口收尾，等它交来的快照里没有这个窗口了再关。
    fn close(&mut self, window: WindowId) -> bool {
        if let Some(window) = SideWindow::of(window) {
            self.send(Message::SideWindowClosed(window));
        }
        true
    }

    /// 控件没用掉的键交给主窗口，按用户设的快捷键办（Esc 先收确认、二级页再关窗口，属性窗口里的刷新键）。
    /// 只有 Esc 算用掉：别的键（Tab 换焦点）框架照常处理。设置窗口里 Ctrl+F 是搜设置。
    fn shortcut(&mut self, window: WindowId, key: &KeyInput) -> bool {
        if window == SideWindow::Settings.id() && finds(key) {
            self.settings_search.focused = true;
            return true;
        }
        let (Some(window), Some(press)) = (SideWindow::of(window), KeyPress::from_tondo(key))
        else {
            return false;
        };
        self.send(Message::SideWindowKey(window, press));
        key.key == Key::Escape
    }

    fn started(&mut self, handle: Handle<Self>) {
        self.pictures.icons.system_icons.fetch_on(
            self.executor.clone(),
            handle.clone(),
            |app| &mut app.pictures.icons.system_icons,
            |app| app.send(Message::IconThemeWanted),
        );
        let link = Arc::clone(&self.link);
        let mut link = link
            .lock()
            .expect("锁里只放句柄、快照和一个标记，拿着锁时不会出错");
        if let Some(snapshot) = link.pending.take() {
            self.show(snapshot);
        }
        if link.closing {
            self.closing = true;
        }
        link.handle = Some(handle);
    }
}
