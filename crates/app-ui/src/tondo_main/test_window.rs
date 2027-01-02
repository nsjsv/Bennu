//! 测试用的主窗口：真的排版、画、收按键和指针，只是派出去的活没有线程跑（见 [`Window::work_until`]）。

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use file_core::{DirectoryEntry, EntryMetadata, FileKind};
use futures::{FutureExt, StreamExt};
use tondo::{
    Application, Canvas, Damage, FrameContext, InputEvent, Key, KeyInput, Modifiers, PointerButton,
    Size,
};
use tondo_ui::readable::check_readable;
use tondo_ui::{List, Runtime, MAIN_WINDOW};

use super::preview_window::tests::shell;
use super::MainShell;
use crate::app::FileBrowser;
use crate::model::{
    BrowserLocation, BrowserViewMode, DirectoryCollectionPhase, DirectoryEntrySnapshot,
    ExpandedDirectoryStatus, Message, NavigationMode,
};
use crate::shortcuts::LetterMode;
use crate::task::Action;

pub(in crate::tondo_main) const SIZE: Size = Size {
    width: 1400,
    height: 900,
};

pub(in crate::tondo_main) const EVERY_VIEW: [BrowserViewMode; 5] = BrowserViewMode::ALL;

/// 一个开着的主窗口，看着 `/files`，里面是 `entries`。
pub(in crate::tondo_main) struct Window {
    pub(in crate::tondo_main) runtime: Runtime<MainShell>,
    pub(in crate::tondo_main) canvas: Canvas,
    pub(in crate::tondo_main) now: Instant,
    /// 后台又交了东西回来，还没收。
    woken: Arc<AtomicBool>,
}

impl Window {
    pub(in crate::tondo_main) fn showing(
        view_mode: BrowserViewMode,
        entries: impl Into<DirectoryEntrySnapshot>,
    ) -> Self {
        Self::of(shell(), view_mode, entries)
    }

    pub(in crate::tondo_main) fn of(
        mut shell: MainShell,
        view_mode: BrowserViewMode,
        entries: impl Into<DirectoryEntrySnapshot>,
    ) -> Self {
        // 别的文件夹也这样看：换地方、分屏以后还是这种视图。
        shell.browser.show_folders_in(view_mode);
        let tab = shell.browser.tab_mut();
        tab.location = BrowserLocation::Directory(PathBuf::from("/files"));
        tab.choose_view_mode(view_mode);
        tab.entries = entries.into();
        tab.directory_collection_phase = DirectoryCollectionPhase::Ready;
        let mut runtime = Runtime::new(shell);
        let woken = Arc::new(AtomicBool::new(false));
        let waker = Arc::clone(&woken);
        runtime.set_waker(Arc::new(move || waker.store(true, Ordering::Relaxed)));
        runtime.configure(MAIN_WINDOW, SIZE, 1.0);
        let mut window = Self {
            runtime,
            canvas: Canvas::new(SIZE.width, SIZE.height),
            now: Instant::now(),
            woken,
        };
        window.settle();
        window
    }

    pub(in crate::tondo_main) fn frame(&mut self) {
        self.paint();
        check_readable(self.runtime.accessibility_tree(MAIN_WINDOW));
    }

    /// 只画一帧，不查读屏读到什么：量耗时用，平时用不着读屏的那一份。
    pub(in crate::tondo_main) fn paint(&mut self) {
        let context = FrameContext {
            now: self.now,
            previous_frame: Duration::ZERO,
        };
        self.runtime.paint(
            MAIN_WINDOW,
            context,
            &mut self.canvas,
            &mut Damage::default(),
        );
        self.now += Duration::from_millis(16);
    }

    /// 画到动画都走完。
    pub(in crate::tondo_main) fn settle(&mut self) {
        for _ in 0..40 {
            self.frame();
        }
    }

    pub(in crate::tondo_main) fn send(&mut self, event: InputEvent) {
        self.input(event);
        self.settle();
    }

    /// 收了一下按键、指针，还没画。
    pub(in crate::tondo_main) fn input(&mut self, event: InputEvent) {
        self.runtime
            .input(MAIN_WINDOW, event, &mut Default::default());
    }

    /// 依次按下这些字母，大写的按着 Shift。
    pub(in crate::tondo_main) fn type_letters(&mut self, letters: &str) {
        for letter in letters.chars() {
            let input = KeyInput {
                key: Key::Other,
                text: Some(letter.to_string()),
                modifiers: Modifiers {
                    shift: letter.is_ascii_uppercase(),
                    ..Modifiers::default()
                },
            };
            let pressed = crate::tondo_main::keys::key_pressed(&input).expect("字母状态机都认");
            self.run(pressed);
        }
    }

    /// 状态机收一条消息，派出去的活不用等什么的当场做完。
    pub(in crate::tondo_main) fn run(&mut self, message: Message) {
        self.change(move |shell| run(shell, message));
    }

    pub(in crate::tondo_main) fn key(&mut self, key: Key) {
        self.held(Modifiers::default(), key);
    }

    pub(in crate::tondo_main) fn held(&mut self, modifiers: Modifiers, key: Key) {
        self.send(InputEvent::Key(KeyInput {
            key,
            text: None,
            modifiers,
        }));
    }

    /// 选中的那一项叫什么。
    pub(in crate::tondo_main) fn chosen(&self) -> Option<String> {
        let selected = self.browser().tab().selected.as_ref()?;
        Some(selected.file_name()?.to_string_lossy().into_owned())
    }

    pub(in crate::tondo_main) fn press(&mut self, (x, y): (f64, f64), button: PointerButton) {
        self.send(InputEvent::PointerMoved { x, y });
        self.send(InputEvent::PointerPressed { x, y, button });
        self.send(InputEvent::PointerReleased { x, y, button });
    }

    /// 第几个列表靠右下角的一点：里面没有东西的地方。
    pub(in crate::tondo_main) fn blank_of(&self, list: usize) -> (f64, f64) {
        let area = self.runtime.bounds_of::<List<MainShell>>(MAIN_WINDOW)[list];
        (
            f64::from(area.x + area.width - 30),
            f64::from(area.y + area.height - 30),
        )
    }

    pub(in crate::tondo_main) fn menu_is_open(&self) -> bool {
        self.runtime.popups(MAIN_WINDOW).len() == 1
    }

    pub(in crate::tondo_main) fn vim(&mut self) {
        self.change(|shell| shell.dispatch(Message::LetterModeSelected(LetterMode::Vim)));
    }

    pub(in crate::tondo_main) fn change(
        &mut self,
        change: impl FnOnce(&mut MainShell) + Send + 'static,
    ) {
        self.begin(change);
        self.settle();
    }

    /// 改了状态，还没画。
    pub(in crate::tondo_main) fn begin(
        &mut self,
        change: impl FnOnce(&mut MainShell) + Send + 'static,
    ) {
        let handle = self.runtime.app().handle.clone();
        handle.expect("窗口开着就有句柄").update(change);
        self.woken();
        self.runtime
            .window_requests(MAIN_WINDOW, &mut Default::default());
    }

    /// 收下后台交回来的，全收完；要开别的程序的，像不给激活令牌的窗口管理器那样答一声。
    pub(in crate::tondo_main) fn woken(&mut self) {
        while self.woken.swap(false, Ordering::Relaxed) {
            self.runtime.woken();
        }
        for launch in self.runtime.launches() {
            self.runtime.launch_token(launch, None);
        }
    }

    /// 去盘上真有的一个文件夹，还没读完。
    pub(in crate::tondo_main) fn open_folder(&mut self, folder: PathBuf) {
        self.begin(move |shell| {
            let _runtime = shell.executor.enter();
            let opened = shell
                .browser
                .navigate_to(folder, NavigationMode::RecordHistory);
            shell.spawn(opened);
        });
    }

    /// 派出去的活在这里接着跑，跑到 `done`。
    pub(in crate::tondo_main) fn work_until(&mut self, done: impl Fn(&FileBrowser) -> bool) {
        self.work_and_draw_until(done, |_| {});
    }

    /// 同 [`Self::work_until`]，每收一次后台交回来的就叫一次 `draw`。
    pub(in crate::tondo_main) fn work_and_draw_until(
        &mut self,
        done: impl Fn(&FileBrowser) -> bool,
        mut draw: impl FnMut(&mut Self),
    ) {
        let started = Instant::now();
        while !done(self.browser()) {
            assert!(started.elapsed() < Duration::from_secs(20), "一直没做完");
            self.work_for(Duration::from_millis(1));
            self.woken();
            draw(self);
        }
    }

    /// 派出去的活接着跑这么久，交回来的还没收。
    pub(in crate::tondo_main) fn work_for(&self, time: Duration) {
        let executor = &self.runtime.app().executor;
        executor.block_on(async { tokio::time::sleep(time).await });
    }

    /// 刚展开的 `folder` 读完了：里面只有 `inside` 一个文件。
    pub(in crate::tondo_main) fn read(&mut self, folder: &DirectoryEntry, inside: &str) {
        let at = folder.path().to_path_buf();
        let path = at.join(inside);
        let inside = DirectoryEntry::new(path, FileKind::File, EntryMetadata::default(), false);
        self.change(move |shell| {
            let open = &mut shell.browser.tab_mut().expanded_directories;
            let folder = open.get_mut(&at).expect("展开着的才会读");
            folder.entries = vec![inside].into();
            folder.status = ExpandedDirectoryStatus::Loaded;
        });
    }

    pub(in crate::tondo_main) fn browser(&self) -> &FileBrowser {
        &self.runtime.app().browser
    }
}

pub(in crate::tondo_main) fn run(shell: &mut MainShell, message: Message) {
    let _runtime = shell.executor.enter();
    let Some(mut actions) = shell.browser.update(message).into_stream() else {
        return;
    };
    // 一起派出去的好几件，问一次不一定每件都轮到。
    let mut asked_in_vain = 0;
    while asked_in_vain < 4 {
        match actions.next().now_or_never() {
            None => asked_in_vain += 1,
            Some(None) => return,
            Some(Some(Action::Request(request))) => shell.perform(request),
            Some(Some(Action::Output(message))) => run(shell, message),
        }
    }
}
