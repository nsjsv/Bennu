//! 空格开的预览窗口：选择窗之外的一个窗口（`App::windows` 里多一项），挂在开它的那个选择窗下面。开不开、多大、全屏
//! 没有都是预览状态机说了算（`PreviewEngine::preview_window` 记着这个窗口的 `window::Id`，门户按它认窗口）；这里把
//! 它说的照着报给 Tondo，窗口那边的事（关、改大小、焦点）换成门户原来就认的消息交回去。内容和主窗口的预览同一套
//! 画法（`bennu_preview::tondo_panel::window_preview`），顶栏：窗口按钮、「固定」、正中的文件名。

use bennu_localization::tr;
use bennu_preview::engine::{preview_min_size, preview_window_size_for_content};
use bennu_preview::preview::{PreviewSize, VideoPreviewPlaybackStatus};
use bennu_preview::preview_message::PreviewMessage;
use bennu_preview::tondo_panel::{window_preview, PreviewHost};
use bennu_preview::window_shell::HEADER_BAR_HEIGHT;
use bennu_theme::icons::IconSymbol;
use bennu_theme::window_controls::WindowControlSide;
use bennu_tondo::window_controls::window_controls;
use bennu_ui_types::image::Handle;
use tondo::{Activation, Parent, Resize};
use tondo_ui::{
    between, column, container, drag_window, fill, icon_button, text, tooltip, Align, Edges,
    Element, Window, WindowId, WindowState,
};

use super::PortalShell;
use crate::Message;

/// 预览窗口在 Tondo 里的编号（选择窗从 1 往上数）。
pub(super) const PREVIEW_WINDOW: WindowId = WindowId::MAX;
/// 顶栏两头离窗口边多远。
const HEADER_INSET: f32 = 10.0;
/// 顶栏一头的几个按钮之间。
pub(super) const HEADER_GAP: f32 = 4.0;

/// 预览窗口这边记着的：最近一次要窗口改成多大、要不要提到前面、窗口管理器最新给的状态。
#[derive(Default)]
pub(super) struct PreviewWindowShell {
    /// 状态机上次要的大小（`pending_preview_resize`）：变成新的一次时换一个 [`Resize`]。
    last_pending: Option<PreviewSize>,
    resize: Option<Resize>,
    pub(super) activation: Option<Activation>,
    pub(super) state: WindowState,
    /// 上次告诉门户的「有没有焦点」。窗口管理器还没说过有焦点时，没焦点不算失焦：刚开的窗口没被给焦点（防抢
    /// 焦点）就关掉不对。
    told_active: Option<bool>,
}

impl PreviewWindowShell {
    /// 门户处理完一条消息以后：要了新的大小就记一次「改成这么大」，窗口关了就忘掉。
    pub(super) fn follow(&mut self, engine: &bennu_preview::engine::PreviewEngine) {
        if engine.preview_window.is_none() {
            *self = Self::default();
            return;
        }
        let pending = engine.pending_preview_resize;
        if let Some(size) = pending.filter(|_| pending != self.last_pending) {
            let window = preview_window_size_for_content(size);
            self.resize = Some(Resize::new(
                window.width.round() as u32,
                window.height.round() as u32,
            ));
        }
        self.last_pending = pending;
    }
}

/// 预览的内容在哪个窗口：预览开着自己的窗口就是它，否则在开预览的那个选择窗里。
pub(super) fn content_window(shell: &PortalShell) -> Option<WindowId> {
    let engine = &shell.daemon.preview.engine;
    match engine.preview_window {
        Some(_) => Some(PREVIEW_WINDOW),
        None => engine
            .owner_window
            .and_then(|owner| shell.windows.ids.get(&owner).copied()),
    }
}

/// 开着的话报预览窗口，挂在开它的选择窗下面。
pub(super) fn window(shell: &PortalShell) -> Option<Window> {
    let engine = &shell.daemon.preview.engine;
    engine.preview_window?;
    let size = preview_window_size_for_content(engine.preview_size);
    let min = preview_min_size(engine.preview_window_profile);
    let mut window = Window::new(PREVIEW_WINDOW, title(shell))
        .size(size.width.round() as u32, size.height.round() as u32)
        .min_size(
            min.width.round() as u32,
            (min.height + HEADER_BAR_HEIGHT).round() as u32,
        )
        .fullscreen(engine.video_fullscreen.is_some());
    if let Some(owner) = engine
        .owner_window
        .and_then(|owner| shell.windows.ids.get(&owner))
    {
        window = window.parent(Parent::Window(*owner));
    }
    window.resize = shell.preview_window.resize.clone();
    window.activation = shell.preview_window.activation.clone();
    let playing = engine
        .video_preview
        .as_ref()
        .is_some_and(|playback| playback.status == VideoPreviewPlaybackStatus::Playing);
    if playing {
        window = window.keep_awake(tr!("Playing video"));
    }
    Some(window)
}

/// 顶栏上、任务栏里的名字：正在看的文件名，没有时是「预览」。
fn title(shell: &PortalShell) -> String {
    match shell
        .daemon
        .preview
        .engine
        .preview_shown_path
        .as_deref()
        .and_then(|path| path.file_name())
    {
        Some(name) => name.to_string_lossy().into_owned(),
        None => tr!("Preview"),
    }
}

pub(super) fn view(shell: &PortalShell) -> Element<PortalShell> {
    let body = window_preview(shell);
    if shell.daemon.preview.engine.video_fullscreen.is_some() {
        return body;
    }
    column![header(shell), container(body).width(fill()).height(fill())].into()
}

/// 顶栏：两头是窗口按钮（照设置放哪边），左边按钮后面是「固定」，文件名在正中（长了从中间省略，不压到按钮）；拖它挪窗口。
fn header(shell: &PortalShell) -> Element<PortalShell> {
    let state = shell.preview_window.state;
    let pinned = shell.daemon.preview.engine.preview_window_pinned;
    let pin = tooltip(
        icon_button(shell.pictures.symbol(IconSymbol::Pin))
            .toggled(pinned)
            .on_press(|shell: &mut PortalShell| {
                shell.dispatch_preview(PreviewMessage::PreviewWindowPinToggled)
            }),
        match pinned {
            true => tr!("Unpin"),
            false => tr!("Pin"),
        },
    );
    let config = &shell.daemon.look.window_controls;
    let controls = |side| window_controls(config, side, state, HEADER_GAP).into_iter();
    let mut left: Vec<_> = controls(WindowControlSide::Left).collect();
    left.push(pin.into());
    let right = controls(WindowControlSide::Right).collect();
    let bar = between(
        tondo_ui::row(left).gap(HEADER_GAP).align(Align::Center),
        text(title(shell)).elide_middle(),
        tondo_ui::row(right).gap(HEADER_GAP).align(Align::Center),
    )
    .gap(HEADER_INSET);
    drag_window(
        container(bar)
            .padding(Edges::symmetric(0.0, HEADER_INSET))
            .align_y(Align::Center)
            .width(fill())
            .height(HEADER_BAR_HEIGHT),
    )
    .into()
}

impl PortalShell {
    /// 点了预览窗口的叉：照门户关窗的路子走（关完收预览会话、焦点还给选择窗）。
    pub(super) fn preview_window_closed(&mut self) {
        if let Some(window) = self.daemon.preview.engine.preview_window {
            self.dispatch(Message::WindowCloseRequested(window));
        }
    }

    /// Tondo 照着做一次就算数：窗口量出来多大就是多大。
    pub(super) fn preview_window_resized(&mut self, (width, height): (u32, u32)) {
        let Some(window) = self.daemon.preview.engine.preview_window else {
            return;
        };
        self.daemon.preview.engine.pending_preview_resize = None;
        self.dispatch(Message::WindowResized {
            window,
            width: width as f32,
            height: height as f32,
        });
    }

    /// 有了焦点、有过焦点又没了时告诉门户：没固定的预览窗口失焦就关。
    pub(super) fn preview_window_state(&mut self, state: WindowState) {
        self.preview_window.state = state;
        let Some(window) = self.daemon.preview.engine.preview_window else {
            return;
        };
        match (self.preview_window.told_active, state.active) {
            (Some(true), true) | (None | Some(false), false) => {}
            (None | Some(false), true) => {
                self.preview_window.told_active = Some(true);
                self.dispatch(Message::WindowFocused(window));
            }
            (Some(true), false) => {
                self.preview_window.told_active = Some(false);
                self.dispatch(Message::WindowUnfocused(window));
            }
        }
    }
}

/// 预览窗口里的内容读的、交回的。
impl PreviewHost for PortalShell {
    fn preview_engine(&self) -> &bennu_preview::engine::PreviewEngine {
        &self.daemon.preview.engine
    }

    fn dispatch_preview(&mut self, message: PreviewMessage) {
        self.dispatch(Message::Preview(message));
    }

    fn file_icon_style(&self) -> bennu_theme::file_icons::FileIconStyle {
        self.daemon.look.file_icon_style
    }

    fn entry_icon(&self, icon: bennu_preview::entry_icons::EntryIcon, side: f32) -> Element<Self> {
        self.pictures.entry_icon(icon, self.dark_theme(), side)
    }

    fn symbol(&self, symbol: IconSymbol) -> tondo_ui::Icon {
        self.pictures.symbol(symbol)
    }

    fn thumbnail(&self, handle: &Handle) -> Option<tondo_ui::Image> {
        let placeholder = PortalShell::thumbnail(self, handle);
        self.thumbnails.borrow_mut().let_go(handle);
        placeholder
    }

    /// 字号、换行读主程序记住的值，本次会话里改了只当次有效。
    fn text_view(&self) -> bennu_preview::text_view::TextViewSettings {
        self.daemon.preview.preferences.text_view
    }

    fn dark_theme(&self) -> bool {
        self.dark()
    }

    /// 门户只有预览窗口，内容多大按窗口大小算（[`PortalShell::preview_window_resized`]），不用这里的。
    fn preview_panel_sized(
        &mut self,
        _surface: bennu_preview::engine::PreviewLoadSurface,
        _size: PreviewSize,
    ) {
    }
}
