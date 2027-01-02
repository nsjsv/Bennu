//! 浮在文件上面的两样：窗口底下的一句话（出错了、撤销）和打字跳转的那一小块。都在文件区底下居中，让开底下的条、终端、
//! 画廊的名字和那一条小的；两样都在时打字的在上面。

use std::time::Duration;

use tondo_ui::{column, space, toast, unfold, Edges, Element};

use super::MainShell;
use crate::app::gallery::{CAPTION_HEIGHT, FILM_HEIGHT};
use crate::app::FileBrowser;
use crate::formatting::format_middle_ellipsized_text;
use crate::model::{BrowserPaneId, BrowserTab, BrowserViewMode, Message};

/// 出错提示最多这么多字（三四行），长了从中间省略。
const ERROR_MAX_CHARS: usize = 240;
/// 出错提示停多久，字越多停得越久：来得及读完。
const ERROR_LINGER: Duration = Duration::from_secs(5);
const ERROR_LINGER_PER_CHAR: Duration = Duration::from_millis(25);
/// 「已移到回收站 · 撤销」停多久：看清了再把手挪过去点，要比一句话久一点。
const UNDO_LINGER: Duration = Duration::from_secs(6);
/// 那一句、打字的那一小块各占多高，连底下空的（逻辑像素）。
const NOTICE_ROOM: f32 = 60.0;
const LETTERS_ROOM: f32 = 56.0;

/// 窗格 `pane` 的文件底下多高正被这两样盖着：选中挪到哪都露在它们上面。
pub(super) fn covered_below(browser: &FileBrowser, pane: BrowserPaneId) -> f32 {
    let typing = pane == browser.active_pane_id() && !browser.type_ahead.typed().is_empty();
    let letters = if typing { LETTERS_ROOM } else { 0.0 };
    let notice = if says_below(browser) {
        NOTICE_ROOM
    } else {
        0.0
    };
    letters + notice
}

/// 垫在打字那一小块下面，把它顶到别的上面去。
pub(super) fn held_up(shell: &MainShell, tab: &BrowserTab) -> Element<MainShell> {
    let notice = says_below(&shell.browser).then(|| space(0, NOTICE_ROOM).into());
    column![unfold(notice), space(0, gallery_foot(tab))].into()
}

/// 画廊的大图底下写着名字，再下面有一条小的。
fn gallery_foot(tab: &BrowserTab) -> f32 {
    match tab.view_mode() {
        BrowserViewMode::Gallery => CAPTION_HEIGHT + FILM_HEIGHT,
        BrowserViewMode::Columns
        | BrowserViewMode::List
        | BrowserViewMode::Icons
        | BrowserViewMode::Compact
        | BrowserViewMode::Tiles
        | BrowserViewMode::Content => 0.0,
    }
}

/// 文件区外面四边各有多宽的别的东西。
fn around(shell: &MainShell) -> Edges {
    let browser = &shell.browser;
    let panes = browser.pane_layout.visible_pane_ids().into_iter();
    let feet = panes.map(|pane| gallery_foot(browser.pane_tab(pane)));
    Edges {
        left: browser.sidebar_layout_width(),
        right: browser.right_dock_layout_width(),
        bottom: browser.bottom_drawer_height() + feet.fold(0.0, f32::max),
        ..Edges::ZERO
    }
}

/// 窗口底下浮出来的一句，同时只有一句：出错了说为什么，点「关闭」马上收；没出错，刚把东西挪到了看不见的地方就说去了哪，
/// 点「撤销」拿回来。停够了自己收（指针停在上面不收）。收起时还要往下落一会儿，落的时候照样写着原来那句。
pub(super) fn notice_below(shell: &MainShell) -> Element<MainShell> {
    let mut last = shell.last_notice.borrow_mut();
    if let Some((error, generation)) = shell.browser.current_error_notification() {
        let error = format_middle_ellipsized_text(error, ERROR_MAX_CHARS);
        let linger = ERROR_LINGER + ERROR_LINGER_PER_CHAR * error.chars().count() as u32;
        let dismiss = Message::GlobalErrorNotificationDismissed(generation);
        *last = (error, tr!("Close"));
        // 两种各数各的，错开不撞。
        return risen(
            shell,
            &last,
            2 * generation,
            linger,
            dismiss.clone(),
            dismiss,
        );
    }
    if let Some((sentence, revision)) = shell.browser.undo_offer() {
        *last = (sentence.to_owned(), tr!("Undo"));
        let passed = Message::UndoOfferPassed(revision);
        let undo = Message::UndoFileOperations(1);
        return risen(shell, &last, 2 * revision + 1, UNDO_LINGER, undo, passed);
    }
    let (sentence, label) = last.clone();
    let falling = toast(sentence, false).within(around(shell));
    falling.action(label, |_| {}).into()
}

/// 窗口底下现在浮着一句没有。
fn says_below(browser: &FileBrowser) -> bool {
    browser.current_error_notification().is_some() || browser.undo_offer().is_some()
}

/// 升起来的一句 `sentence`，旁边写着 `label`。
fn risen(
    shell: &MainShell,
    (sentence, label): &(String, String),
    occurrence: u64,
    linger: Duration,
    pressed: Message,
    passed: Message,
) -> Element<MainShell> {
    toast(sentence.clone(), true)
        .within(around(shell))
        .occurrence(occurrence)
        .linger(linger)
        .action(label.clone(), move |shell: &mut MainShell| {
            shell.dispatch(pressed.clone());
        })
        .on_timeout(move |shell: &mut MainShell| shell.dispatch(passed.clone()))
        .into()
}
