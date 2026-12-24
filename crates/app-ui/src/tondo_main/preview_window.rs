//! 空格开的预览窗口：主窗口的第二个窗口（`App::windows` 里多一项），挂在主窗口下面。开不开、多大、全屏没有都
//! 是预览状态机说了算（`PreviewEngine::preview_window` 记着这个窗口的 `window::Id`，状态机按它认窗口）；这里把
//! 它说的照着报给 Tondo，窗口那边的事（关、改大小、焦点）换成状态机原来就认的消息交回去。
//!
//! 内容和停靠栏同一套画法（`bennu_preview::tondo_panel::window_preview`），顶栏：窗口按钮、「固定」、
//! 正中的文件名；视频全屏时没有顶栏，内容铺满屏幕。

use bennu_localization::tr;
use bennu_preview::engine::video_fullscreen::VideoFullscreen;
use bennu_preview::engine::{preview_min_size, preview_window_size_for_content};
use bennu_preview::preview::{PreviewSize, VideoPreviewPlaybackStatus};
use bennu_preview::preview_message::PreviewMessage;
use bennu_preview::tondo_panel::{window_preview, PreviewHost};
use bennu_preview::window_shell::HEADER_BAR_HEIGHT;
use bennu_theme::icons::IconSymbol;
use bennu_theme::window_controls::WindowControlSide;
use tondo::{Activation, Parent, Resize};
use tondo_ui::{
    column, container, drag_window, fill, icon_button, layers, space, text, tooltip, Align, Edges,
    Element, TextSize, Tone, Window, WindowId, WindowState, MAIN_WINDOW,
};

use super::toolbar::window_controls_for;
use super::MainShell;
use crate::model::Message;

/// 预览窗口的编号（主窗口是 [`MAIN_WINDOW`]）。
pub(super) const PREVIEW_WINDOW: WindowId = 1;
/// 顶栏两头离窗口边多远。
const HEADER_INSET: f32 = 10.0;

/// 预览窗口这边记着的：最近一次要窗口改成多大、窗口管理器最新给的状态。
#[derive(Default)]
pub(super) struct PreviewWindowShell {
    /// 状态机上次要的大小（`pending_preview_resize`）：变成新的一次时换一个 [`Resize`]。
    last_pending: Option<PreviewSize>,
    resize: Option<Resize>,
    activation: Option<Activation>,
    pub(super) state: WindowState,
    /// 上次告诉状态机的「有没有焦点」。窗口管理器还没说过有焦点时，没焦点不算失焦：刚开的窗口没被给焦点（防抢
    /// 焦点）就关掉不对。
    told_active: Option<bool>,
}

impl PreviewWindowShell {
    /// 让开着的预览窗口拿焦点。
    pub(super) fn focus(&mut self) {
        self.activation = Some(Activation::new(None));
    }

    /// 状态机处理完一条消息以后：要了新的大小就记一次「改成这么大」，窗口关了就忘掉。
    pub(super) fn follow(&mut self, engine: &bennu_preview::engine::PreviewEngine) {
        if engine.preview_window.is_none() {
            *self = Self::default();
            return;
        }
        let pending = engine.pending_preview_resize;
        if pending.is_some() && pending != self.last_pending {
            if let Some(size) = pending {
                let window = preview_window_size_for_content(size);
                self.resize = Some(Resize::new(
                    window.width.round() as u32,
                    window.height.round() as u32,
                ));
            }
        }
        self.last_pending = pending;
    }
}

/// 开着的话报预览窗口。
pub(super) fn window(shell: &MainShell) -> Option<Window> {
    let engine = &shell.browser.preview_engine;
    engine.preview_window?;
    let size = preview_window_size_for_content(engine.preview_size);
    let min = preview_min_size(engine.preview_window_profile);
    let mut window = Window::new(PREVIEW_WINDOW, title(shell))
        .size(size.width.round() as u32, size.height.round() as u32)
        .min_size(
            min.width.round() as u32,
            (min.height + HEADER_BAR_HEIGHT).round() as u32,
        )
        .parent(Parent::Window(MAIN_WINDOW))
        .backdrop(shell.browser.user_config().window_transparency.backdrop())
        .fullscreen(engine.video_fullscreen == Some(VideoFullscreen::PreviewWindow));
    window.resize = shell.preview_window.resize.clone();
    window.icon = shell.browser.window_icon();
    window.activation = shell.preview_window.activation.clone();
    if video_playing(shell) {
        window = window.keep_awake(tr!("Playing video"));
    }
    Some(window)
}

/// 预览的内容在哪个窗口：预览窗口开着就是它，否则在主窗口的停靠栏。
pub(super) fn content_window(shell: &MainShell) -> WindowId {
    match shell.browser.preview_engine.preview_window {
        Some(_) => PREVIEW_WINDOW,
        None => MAIN_WINDOW,
    }
}

/// 预览里有视频在放：放视频的那个窗口（[`content_window`]）开着不让屏幕变黑。
pub(super) fn video_playing(shell: &MainShell) -> bool {
    shell
        .browser
        .preview_engine
        .video_preview
        .as_ref()
        .is_some_and(|playback| playback.status == VideoPreviewPlaybackStatus::Playing)
}

/// 顶栏上、任务栏里的名字：正在看的文件名，没有时是「预览」。
fn title(shell: &MainShell) -> String {
    shell
        .browser
        .preview_engine
        .preview_shown_path
        .as_deref()
        .and_then(|path| path.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| tr!("Preview"))
}

pub(super) fn view(shell: &MainShell) -> Element<MainShell> {
    let body = window_preview(shell);
    if shell.browser.preview_engine.video_fullscreen == Some(VideoFullscreen::PreviewWindow) {
        return body;
    }
    let sheet = container(body)
        .background(Tone::Sheet)
        .width(fill())
        .height(fill());
    column![header(shell), sheet].into()
}

/// 顶栏：两头是窗口按钮（照设置放哪边），左边按钮后面是「固定」，文件名在正中；拖它挪窗口。
fn header(shell: &MainShell) -> Element<MainShell> {
    let state = shell.preview_window.state;
    let pinned = shell.browser.preview_engine.preview_window_pinned;
    let pin = tooltip(
        icon_button(shell.symbol(IconSymbol::Pin))
            .toggled(pinned)
            .on_press(|shell: &mut MainShell| {
                shell.dispatch_preview(PreviewMessage::PreviewWindowPinToggled)
            }),
        if pinned { tr!("Unpin") } else { tr!("Pin") },
    );
    let mut ends = window_controls_for(shell, WindowControlSide::Left, state);
    ends.push(pin.into());
    ends.push(space(fill(), 0).into());
    ends.extend(window_controls_for(shell, WindowControlSide::Right, state));
    let ends = tondo_ui::row(ends)
        .gap(4.0)
        .align(Align::Center)
        .padding(Edges::symmetric(0.0, HEADER_INSET))
        .width(fill())
        .height(HEADER_BAR_HEIGHT);
    let name = container(text(title(shell)).size(TextSize::Body))
        .center()
        .width(fill())
        .height(HEADER_BAR_HEIGHT);
    drag_window(layers(vec![name.into(), ends.into()]).width(fill())).into()
}

impl MainShell {
    /// 预览窗口那边的事：换成状态机原来就认的消息（按状态机的 `window::Id`）。
    pub(super) fn preview_window_closed(&mut self) {
        if let Some(window) = self.browser.preview_engine.preview_window {
            self.dispatch(Message::AuxiliaryWindowCloseRequested(window));
        }
    }

    /// Tondo 照着做一次就算数：窗口量出来多大就是多大。
    pub(super) fn preview_window_resized(&mut self, (width, height): (u32, u32)) {
        let Some(window) = self.browser.preview_engine.preview_window else {
            return;
        };
        self.browser.preview_engine.pending_preview_resize = None;
        self.dispatch(Message::AuxiliaryWindowResized(
            window,
            width as f32,
            height as f32,
        ));
    }

    /// 有了焦点、有过焦点又没了时告诉状态机：没固定的预览窗口失焦就关。
    pub(super) fn preview_window_state(&mut self, state: WindowState) {
        self.preview_window.state = state;
        let Some(window) = self.browser.preview_engine.preview_window else {
            return;
        };
        let told = self.preview_window.told_active;
        match (told, state.active) {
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

#[cfg(test)]
#[path = "preview_window_tests.rs"]
pub(super) mod tests;
