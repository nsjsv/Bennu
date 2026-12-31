//! 空格开的预览窗口：主窗口的第二个窗口（`App::windows` 里多一项），挂在主窗口下面。开不开、多大、全屏没有都
//! 是预览状态机说了算（`PreviewEngine::preview_window` 记着这个窗口的 `window::Id`，状态机按它认窗口）；这里把
//! 它说的照着报给 Tondo，窗口那边的事（关、改大小、焦点）换成状态机原来就认的消息交回去。
//!
//! 内容和停靠栏同一套画法（`bennu_preview::tondo_panel::window_preview`），顶栏：窗口按钮、「固定」、
//! 正中的文件名，看的是能就地改的 Markdown 时右边有「编辑」，点了这个窗口就成了编辑窗口（`article_window.rs`）；
//! 视频全屏时没有顶栏，内容铺满屏幕。

use std::path::PathBuf;

use bennu_localization::tr;
use bennu_preview::engine::video_fullscreen::VideoFullscreen;
use bennu_preview::engine::{preview_min_size, preview_window_size_for_content, PreviewEngine};
use bennu_preview::preview::{PreviewSize, VideoPreviewPlaybackStatus};
use bennu_preview::preview_message::PreviewMessage;
use bennu_preview::tondo_panel::{window_preview, PreviewHost};
use bennu_preview::window_shell::HEADER_BAR_HEIGHT;
use bennu_theme::icons::IconSymbol;
use bennu_theme::window_controls::WindowControlSide;
use bennu_tondo::window_controls::window_controls;
use tondo::{Activation, KeyInput, Parent, Resize};
use tondo_ui::{
    between, column, container, drag_window, fill, icon_button, reveal, text, tooltip, unfold,
    Align, Edges, Element, Tone, Window, WindowId, WindowState, MAIN_WINDOW,
};

use super::article_window::notice;
use super::MainShell;
use crate::model::Message;

/// 顶栏两头离窗口边多远。
const HEADER_INSET: f32 = 10.0;
/// 顶栏一头的几个按钮之间。
pub(super) const HEADER_GAP: f32 = 4.0;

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
    /// 这个文件不能就地改，为什么：还看着它时写在内容上面。
    pub(super) refused: Option<(PathBuf, String)>,
}

impl PreviewWindowShell {
    /// 让开着的预览窗口拿焦点。
    pub(super) fn focus(&mut self) {
        self.activation = Some(Activation::new(None));
    }

    pub(super) fn refuse_editing(&mut self, path: PathBuf, reason: String) {
        self.refused = Some((path, reason));
    }

    /// 状态机处理完一条消息以后：要了新的大小就记一次「改成这么大」，窗口关了就忘掉。
    pub(super) fn follow(&mut self, engine: &PreviewEngine) {
        if engine.preview_window.is_none() {
            *self = Self::default();
            return;
        }
        let pending = engine.pending_preview_resize;
        if pending.is_some() && pending != self.last_pending {
            if let Some(size) = pending {
                let (width, height) = window_size(size);
                self.resize = Some(Resize::new(width, height));
            }
        }
        self.last_pending = pending;
    }
}

fn window_size(content: PreviewSize) -> (u32, u32) {
    let size = preview_window_size_for_content(content);
    (size.width.round() as u32, size.height.round() as u32)
}

/// 开着的预览窗口现在多大。
pub(super) fn size(engine: &PreviewEngine) -> (u32, u32) {
    window_size(engine.preview_size)
}

/// 开着的预览窗口在 Tondo 那边的编号：每开一次都是新的。
pub(super) fn window_id(engine: &PreviewEngine) -> Option<WindowId> {
    engine.preview_window.map(|window| window.number())
}

/// 开着的话报预览窗口。
pub(super) fn window(shell: &MainShell) -> Option<Window> {
    let engine = &shell.browser.preview_engine;
    let (width, height) = size(engine);
    let min = preview_min_size(engine.preview_window_profile);
    let mut window = Window::new(window_id(engine)?, title(shell))
        .size(width, height)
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
    window_id(&shell.browser.preview_engine).unwrap_or(MAIN_WINDOW)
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
    column![header(shell), unfold(refusal(shell)), sheet].into()
}

/// 正看着的这个文件为什么不能就地改。
fn refusal(shell: &MainShell) -> Option<Element<MainShell>> {
    let (path, reason) = shell.preview_window.refused.as_ref()?;
    let shown = shell.browser.preview_engine.preview_shown_path.as_ref();
    (shown == Some(path)).then(|| notice(shell, reason.clone(), Vec::new()))
}

/// 顶栏：两头是窗口按钮（照设置放哪边），左边按钮后面是「固定」，右边按钮前面是「编辑」。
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
    let config = &shell.browser.user_config().window_controls;
    let controls = |side| window_controls(config, side, state, HEADER_GAP);
    let mut left: Vec<_> = controls(WindowControlSide::Left).into_iter().collect();
    left.push(pin.into());
    let edit = shell.previewed_article_is_editable().then(|| {
        let edit = icon_button(shell.symbol(IconSymbol::Pencil))
            .on_press(|shell: &mut MainShell| shell.edit_previewed_article());
        tooltip(edit, tr!("Edit (Ctrl+E)")).into()
    });
    let mut right = vec![reveal(edit).into()];
    right.extend(controls(WindowControlSide::Right));
    header_bar(left, text(title(shell)).elide_middle(), right)
}

/// 预览、编辑窗口的顶栏：名字在正中（长了从中间省略，不压到两头的按钮），拖它挪窗口。
pub(super) fn header_bar(
    left: Vec<Element<MainShell>>,
    name: impl Into<Element<MainShell>>,
    right: Vec<Element<MainShell>>,
) -> Element<MainShell> {
    let bar = between(
        tondo_ui::row(left).gap(HEADER_GAP).align(Align::Center),
        name,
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

impl MainShell {
    /// Ctrl+E 就地改；别的键照旧交给状态机。
    pub(super) fn edits_previewed_article(&mut self, key: &KeyInput) -> bool {
        let held = key.modifiers;
        let asked = held.ctrl
            && !(held.shift || held.alt || held.logo)
            && key
                .text
                .as_deref()
                .is_some_and(|text| text.eq_ignore_ascii_case("e"))
            && self.previewed_article_is_editable();
        if asked {
            self.edit_previewed_article();
        }
        asked
    }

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
