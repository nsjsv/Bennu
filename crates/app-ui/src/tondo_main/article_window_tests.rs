//! 从头走一遍：选中一篇 Markdown、按空格看、Ctrl+E 改、存、关窗口。读写真的文件。

use std::path::Path;
use std::time::{Duration, Instant};

use file_core::{DirectoryEntry, EntryMetadata, FileKind};
use tondo::accesskit::Role;
use tondo::{
    Application, Canvas, Damage, FrameContext, InputEvent, Key, KeyInput, Modifiers, PointerButton,
    Size, WindowRequests, WindowState,
};
use tondo_ui::readable::check_readable;
use tondo_ui::{App, WindowId};

use super::*;
use crate::model::BrowserViewMode;
use crate::tondo_main::preview_window::tests::shell;
use crate::tondo_main::test_window::Window as MainWindow;

#[path = "article_find_tests.rs"]
mod find_tests;
#[path = "article_links_tests.rs"]
mod links_tests;

const SIZE: Size = Size {
    width: 700,
    height: 500,
};
const CTRL: Modifiers = Modifiers {
    ctrl: true,
    shift: false,
    alt: false,
    logo: false,
};

/// 主窗口，和从它开出来的预览（编辑）窗口。
struct Desk {
    main: MainWindow,
    window: WindowId,
    canvas: Canvas,
    folder: tempfile::TempDir,
}

impl Desk {
    /// 按空格看着 `source` 这篇 `README.md`。
    fn reading(source: &[u8]) -> Self {
        Self::reading_in(
            MainWindow::showing(BrowserViewMode::List, Vec::new()),
            source,
        )
    }

    /// 旁边有一张红的 `red.png`。
    fn reading_in(mut main: MainWindow, source: &[u8]) -> Self {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("README.md"), source).unwrap();
        image::RgbImage::from_pixel(200, 100, image::Rgb([255, 0, 0]))
            .save(folder.path().join("red.png"))
            .unwrap();
        let window = look_at(&mut main, &folder.path().join("README.md"));
        let mut desk = Self {
            main,
            window,
            canvas: Canvas::new(SIZE.width, SIZE.height),
            folder,
        };
        desk.settle();
        desk
    }

    /// 开头那张 `red.png` 已经出来了。
    fn reading_with_pictures(source: &str) -> Self {
        let mut shell = shell();
        // 和解码进程说话要它；别的测试用不着，开着的总线也就碰不到。
        shell.executor = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .into();
        let main = MainWindow::of(shell, BrowserViewMode::List, Vec::new());
        let mut desk = Self::reading_in(main, source.as_bytes());
        let started = Instant::now();
        while !desk.shows_red() {
            assert!(started.elapsed() < Duration::from_secs(20), "图没出来");
            desk.work_a_while();
        }
        desk
    }

    /// 看着时按了 Ctrl+E，编辑窗口出来了。
    fn editing(source: &[u8]) -> Self {
        let mut desk = Self::reading(source);
        desk.ctrl("e");
        desk.work_until(|shell| !shell.articles.is_empty());
        desk.settle();
        desk
    }

    fn path(&self) -> PathBuf {
        self.folder.path().join("README.md")
    }

    fn on_disk(&self) -> Vec<u8> {
        std::fs::read(self.path()).unwrap()
    }

    fn shell(&self) -> &MainShell {
        self.main.runtime.app()
    }

    fn article(&self) -> &Article {
        &self.shell().articles[0]
    }

    /// 派出去的活接着跑，跑到 `done`。
    fn work_until(&mut self, done: impl Fn(&MainShell) -> bool) {
        work_until(&mut self.main, done);
    }

    /// 让派出去的活都有机会做完：等的是「什么都不发生」时用。
    fn work_a_while(&mut self) {
        let started = Instant::now();
        self.work_until(|_| started.elapsed() > Duration::from_millis(200));
        self.settle();
    }

    fn settle(&mut self) {
        let runtime = &mut self.main.runtime;
        // 平台每次照报的开关窗口，这里也报一次。
        let _ = Application::windows(runtime);
        runtime.configure(self.window, SIZE, 1.0);
        for _ in 0..40 {
            self.frame();
        }
    }

    fn frame(&mut self) {
        let context = FrameContext {
            now: self.main.now,
            previous_frame: Duration::ZERO,
        };
        let runtime = &mut self.main.runtime;
        let damage = &mut Damage::default();
        runtime.paint(self.window, context, &mut self.canvas, damage);
        check_readable(runtime.accessibility_tree(self.window));
        self.main.now += Duration::from_millis(16);
    }

    fn send(&mut self, event: InputEvent) {
        let runtime = &mut self.main.runtime;
        runtime.input(self.window, event, &mut WindowRequests::default());
        if !self.titles().is_empty() {
            self.settle();
        }
    }

    fn key(&mut self, key: Key, text: Option<&str>, modifiers: Modifiers) {
        self.send(InputEvent::Key(KeyInput {
            key,
            text: text.map(Into::into),
            modifiers,
        }));
    }

    fn ctrl(&mut self, letter: &str) {
        self.key(Key::Other, Some(letter), CTRL);
    }

    fn type_words(&mut self, words: &str) {
        self.key(Key::Other, Some(words), Modifiers::default());
    }

    /// 写着 `words` 的按钮。问存不存的框里也有「保存」：要下面那个，不是背后顶栏里的。
    fn find(&mut self, words: &str) -> Option<(f64, f64)> {
        let tree = self.main.runtime.accessibility_tree(self.window);
        let buttons = tree.nodes.iter().map(|(_, node)| node);
        let bounds = buttons
            .filter(|node| node.role() == Role::Button && node.label() == Some(words))
            .filter_map(|node| node.bounds())
            .max_by(|one, other| one.y0.total_cmp(&other.y0))?;
        Some(((bounds.x0 + bounds.x1) / 2.0, (bounds.y0 + bounds.y1) / 2.0))
    }

    /// 露着的标题和它们的上沿在窗口里多高。
    fn headings(&mut self) -> std::collections::BTreeMap<String, i32> {
        let tree = self.main.runtime.accessibility_tree(self.window);
        let nodes = tree.nodes.iter().map(|(_, node)| node);
        nodes
            .filter(|node| node.role() == Role::Heading)
            .filter_map(|node| Some((node.label()?.to_owned(), node.bounds()?.y0.round() as i32)))
            .filter(|(_, top)| (100..450).contains(top))
            .collect()
    }

    /// 内容上面那一条说的。
    fn told(&mut self, words: &str) -> bool {
        let tree = self.main.runtime.accessibility_tree(self.window);
        let mut nodes = tree.nodes.iter();
        nodes.any(|(_, node)| {
            let said = node.label().or(node.value()).unwrap_or_default();
            said.contains(words)
        })
    }

    fn click(&mut self, words: &str) {
        let (x, y) = self
            .find(words)
            .unwrap_or_else(|| panic!("没有「{words}」"));
        let button = PointerButton::Primary;
        self.send(InputEvent::PointerMoved { x, y });
        self.send(InputEvent::PointerPressed { x, y, button });
        self.send(InputEvent::PointerReleased { x, y, button });
    }

    /// 窗口拿到、没了焦点。
    fn focused(&mut self, active: bool) {
        self.send(InputEvent::WindowState(WindowState {
            active,
            ..WindowState::default()
        }));
    }

    /// 图（`red.png`）在文章开头画着。
    fn shows_red(&self) -> bool {
        (0..SIZE.width).any(|x| {
            let [red, green, ..] = self.canvas.rgba_at(x, 150);
            red > 250 && green < 5
        })
    }

    fn close(&mut self) {
        self.send(InputEvent::CloseRequested);
    }

    /// 报着的编辑（预览）窗口的标题。
    fn titles(&self) -> Vec<String> {
        let windows = App::windows(self.shell()).into_iter();
        windows
            .filter(|window| window.id == self.window)
            .map(|window| window.title)
            .collect()
    }

    fn saved(&mut self) {
        self.work_until(|shell| shell.articles.iter().all(|open| !open.unsaved()));
        self.settle();
    }
}

fn work_until(main: &mut MainWindow, done: impl Fn(&MainShell) -> bool) {
    let started = Instant::now();
    while !done(main.runtime.app()) {
        assert!(started.elapsed() < Duration::from_secs(20), "一直没做完");
        let pause = async { tokio::time::sleep(Duration::from_millis(1)).await };
        main.runtime.app().executor.block_on(pause);
        main.woken();
    }
}

/// 主窗口里选中 `path` 按空格，等到内容出来。
fn look_at(main: &mut MainWindow, path: &Path) -> WindowId {
    let entry = DirectoryEntry::new(
        path.to_path_buf(),
        FileKind::File,
        EntryMetadata::default(),
        false,
    );
    let selected = path.to_path_buf();
    main.change(move |shell| {
        let tab = shell.browser.tab_mut();
        let folder = selected.parent().expect("在文件夹里").to_path_buf();
        tab.location = BrowserLocation::Directory(folder);
        tab.entries = vec![entry].into();
        tab.selected_paths = [selected.clone()].into_iter().collect();
        tab.selected = Some(selected);
    });
    main.send(InputEvent::Key(KeyInput {
        key: Key::Other,
        text: Some(" ".into()),
        modifiers: Modifiers::default(),
    }));
    let path = path.to_path_buf();
    work_until(main, |shell| {
        let shown = shell.browser.preview_engine.markdown_to_edit();
        shown.is_some_and(|article| article.path() == path)
    });
    let engine = &main.runtime.app().browser.preview_engine;
    engine.preview_window.expect("空格开了窗口").number()
}

/// 点「编辑」不换窗口；改一下标题上标出来，Ctrl+S 只改盘上那几个字节，标记就没了。
#[test]
fn editing_happens_in_the_same_window_and_saving_touches_only_what_changed() {
    let source = "\u{feff}# Title\r\n\r\nsome *words*  \r\n";
    let mut desk = Desk::reading(source.as_bytes());
    desk.click("Edit (Ctrl+E)");
    desk.work_until(|shell| !shell.articles.is_empty());
    desk.settle();
    assert_eq!(desk.article().window, desk.window);
    assert!(desk.shell().browser.preview_engine.preview_window.is_none());
    assert_eq!(desk.titles(), ["README.md"]);
    assert!(desk.find("Save").is_none(), "没改过没什么可存");

    desk.type_words("New ");
    assert_eq!(desk.titles(), ["• README.md"]);
    assert!(desk.find("Save").is_some());
    assert_eq!(desk.on_disk(), source.as_bytes(), "没说存就不写");
    desk.ctrl("s");
    desk.saved();
    assert_eq!(desk.titles(), ["README.md"]);
    let wanted = source.replace("# Title", "New # Title");
    assert_eq!(desk.on_disk(), wanted.as_bytes());

    desk.ctrl("w");
    assert_eq!(desk.titles(), [""; 0], "都存了，关就关");
}

/// 字下面一直到窗口底都是空的：点在那里接着最后写。
#[test]
fn a_click_near_the_bottom_of_the_window_goes_on_writing_at_the_end() {
    let mut desk = Desk::editing("# 测试".as_bytes());
    let (x, y) = (f64::from(SIZE.width) / 2.0, f64::from(SIZE.height) - 4.0);
    let button = PointerButton::Primary;
    desk.send(InputEvent::PointerPressed { x, y, button });
    desk.send(InputEvent::PointerReleased { x, y, button });
    desk.type_words("好");
    assert_eq!(desk.article().draft.text(), "# 测试好");
}

/// 看到一半点「编辑」：窗口里的字一个像素都不挪，放大着看的也一样；停靠栏里的那份以后滚到哪不管它。
#[test]
fn the_words_stay_where_they_are_when_the_page_becomes_an_editor() {
    let source: String = (0..200)
        .map(|index| {
            format!(
                "## Part {index}\n\n{}\n\n",
                "words and words ".repeat(index % 9 * 8)
            )
        })
        .collect();
    for zoom in [100, 150] {
        let mut desk = Desk::reading(source.as_bytes());
        for _ in 0..(zoom - 100) / 10 {
            desk.ctrl("=");
        }
        desk.send(InputEvent::PointerMoved { x: 300.0, y: 300.0 });
        for _ in 0..30 {
            desk.send(InputEvent::Scroll {
                x: 300.0,
                y: 300.0,
                axis: tondo::Axis::Vertical,
                delta: tondo::ScrollDelta::Steps(1.0),
            });
        }
        let before = desk.headings();
        assert!(!before.contains_key("Part 0"), "滚下去了：{before:?}");
        desk.ctrl("e");
        desk.work_until(|shell| !shell.articles.is_empty());
        desk.settle();
        let after = desk.headings();
        for (heading, top) in before {
            // 光标所在那块照原文显示，名字前面多了井号。
            let now = after.get(&heading).or(after.get(&format!("## {heading}")));
            assert_eq!(now, Some(&top), "{heading}，放大到 {zoom}%：{after:?}");
        }
    }
}

/// 旁边的图显示出来；换成编辑器时一直在，不空一下再出来。
#[test]
fn pictures_beside_the_article_stay_when_the_page_becomes_an_editor() {
    let mut desk = Desk::reading_with_pictures("![](red.png)\n\nwords\n");
    desk.ctrl("e");
    desk.work_until(|shell| !shell.articles.is_empty());
    for frame in 0..60 {
        desk.frame();
        assert!(desk.shows_red(), "第 {frame} 帧没有图");
    }
}

/// 有没存的就关窗口：先问。取消还在改；不保存就丢掉；保存是写完再关。
#[test]
fn closing_with_unsaved_words_asks_first() {
    let mut desk = Desk::editing(b"one\n");
    desk.type_words("more ");
    desk.close();
    assert_eq!(desk.titles(), ["• README.md"], "还开着");
    desk.click("Cancel");
    assert!(desk.find("Don't Save").is_none());
    desk.type_words("and ");
    desk.close();
    desk.click("Don't Save");
    assert_eq!(desk.titles(), [""; 0]);
    assert_eq!(desk.on_disk(), b"one\n");

    let mut desk = Desk::editing(b"one\n");
    desk.type_words("more ");
    desk.close();
    // 回车是「保存」。
    desk.key(Key::Enter, None, Modifiers::default());
    desk.work_until(|shell| shell.articles.is_empty());
    assert_eq!(desk.on_disk(), b"more one\n");
}

/// 存着的时候又打了字、又按了保存，紧接着关：后来的也写进去才关。
#[test]
fn words_typed_while_saving_are_saved_too() {
    let mut desk = Desk::editing(b"one\n");
    desk.type_words("a");
    desk.ctrl("s");
    desk.type_words("b");
    desk.ctrl("s");
    desk.close();
    desk.click("Save");
    desk.work_until(|shell| shell.articles.is_empty());
    assert_eq!(desk.on_disk(), b"abone\n");
}

/// 编辑的时候按空格看别的文件、关主窗口：没存的字都在，程序不退；最后一个编辑窗口关了才退。
#[test]
fn unsaved_words_outlive_other_previews_and_the_main_window() {
    let mut desk = Desk::editing(b"one\n");
    desk.type_words("more ");
    let other = desk.folder.path().join("other.md");
    std::fs::write(&other, "other").unwrap();
    let other_window = look_at(&mut desk.main, &other);
    assert_ne!(other_window, desk.window);
    assert_eq!(desk.article().draft.text(), "more one\n");

    desk.main.input(InputEvent::CloseRequested);
    desk.work_a_while();
    let shell = desk.shell();
    let windows = App::windows(shell);
    assert_eq!(windows.len(), 1, "{windows:?}");
    assert_eq!(windows[0].id, desk.window);
    assert!(App::background_work(shell), "再次启动还能重开主窗口");
    desk.ctrl("s");
    desk.saved();
    assert_eq!(desk.on_disk(), b"more one\n");
    desk.close();
    desk.work_until(|shell| !App::background_work(shell));
    assert!(App::windows(desk.shell()).is_empty());
}

/// 别处改了：这里没改过就换成新的；改过就不盖掉，说一声，问要哪一份。
#[test]
fn changes_made_elsewhere_are_taken_in_or_asked_about() {
    let mut desk = Desk::editing(b"one\n");
    desk.focused(false);
    std::fs::write(desk.path(), "two, elsewhere\n").unwrap();
    desk.focused(true);
    desk.work_until(|shell| shell.articles[0].draft.text() == "two, elsewhere\n");
    assert_eq!(desk.titles(), ["README.md"]);

    desk.type_words("mine: ");
    std::fs::write(desk.path(), "three, elsewhere again\n").unwrap();
    desk.ctrl("s");
    desk.work_until(|shell| shell.articles[0].problem.is_some());
    desk.settle();
    assert_eq!(desk.on_disk(), b"three, elsewhere again\n");
    desk.click("Reload");
    desk.saved();
    assert_eq!(desk.article().draft.text(), "three, elsewhere again\n");
    assert!(desk.find("Reload").is_none());
    // 换掉的撤销得回来。
    desk.ctrl("z");
    let undone = desk.article().draft.text();
    assert!(undone.contains("mine: "), "{undone}");
    std::fs::write(desk.path(), "four\n").unwrap();
    desk.ctrl("s");
    desk.work_until(|shell| shell.articles[0].problem.is_some());
    desk.settle();
    desk.click("Save Anyway");
    desk.saved();
    assert_eq!(desk.on_disk(), undone.as_bytes());
}

/// 改着的文件被改了名：存的时候不在老名字下面悄悄再写一个。
#[test]
fn a_renamed_file_is_not_silently_written_under_its_old_name() {
    let mut desk = Desk::editing(b"one\n");
    desk.type_words("more ");
    std::fs::rename(desk.path(), desk.folder.path().join("renamed.md")).unwrap();
    desk.ctrl("s");
    desk.work_until(|shell| shell.articles[0].problem.is_some());
    desk.settle();
    assert!(!desk.path().exists());
    assert!(desk.told("moved or deleted"));
    desk.click("Save Anyway");
    desk.saved();
    assert_eq!(desk.on_disk(), b"more one\n");
}

/// 「仍然保存」连点两下、存着的时候点：一次写完再写下一次，不再问，写进去的是最后的样子。
#[test]
fn saving_anyway_waits_for_the_save_under_way() {
    let mut desk = Desk::editing(b"one\n");
    desk.type_words("more ");
    std::fs::remove_file(desk.path()).unwrap();
    desk.ctrl("s");
    desk.work_until(|shell| shell.articles[0].problem.is_some());
    desk.settle();
    desk.click("Save Anyway");
    desk.click("Save Anyway");
    desk.work_a_while();
    assert_eq!(desk.on_disk(), b"more one\n");
    assert!(!desk.told("moved or deleted"));

    desk.type_words("and ");
    std::fs::remove_file(desk.path()).unwrap();
    desk.ctrl("s");
    desk.work_until(|shell| shell.articles[0].problem.is_some());
    desk.settle();
    desk.ctrl("s");
    desk.click("Save Anyway");
    desk.work_a_while();
    assert_eq!(desk.on_disk(), b"more and one\n");
    assert!(!desk.told("moved or deleted"));
}

/// 点了「重新载入」还没读完就点「仍然保存」：听后一个的，写进去的字还在窗口里。
#[test]
fn a_save_called_for_while_reloading_wins() {
    let mut desk = Desk::editing(b"one\n");
    desk.type_words("more ");
    std::fs::write(desk.path(), "elsewhere\n").unwrap();
    desk.ctrl("s");
    desk.work_until(|shell| shell.articles[0].problem.is_some());
    desk.settle();
    desk.click("Reload");
    desk.click("Save Anyway");
    desk.work_a_while();
    assert_eq!(desk.on_disk(), b"more one\n");
    assert_eq!(desk.article().draft.text(), "more one\n");
    assert_eq!(desk.titles(), ["README.md"]);
}

/// 存不回去的不进编辑器：还是预览，说为什么。
#[test]
fn a_file_that_cannot_be_written_back_stays_a_preview_and_says_why() {
    // UTF-16 读得出来，写回去的不是它。
    let mut desk = Desk::reading(b"\xff\xfe#\0 \0H\0i\0\n\0");
    desk.ctrl("e");
    desk.work_until(|shell| shell.preview_window.refused.is_some());
    desk.settle();
    assert!(desk.shell().articles.is_empty());
    assert!(desk.told("can't be edited here"));
}

/// 同一个文件再点「编辑」：把开着的那个提到前面，不开第二份。
#[test]
fn a_file_being_edited_is_not_opened_twice() {
    let mut desk = Desk::editing(b"one\n");
    let path = desk.path();
    look_at(&mut desk.main, &path);
    desk.main.change(|shell| shell.edit_previewed_article());
    assert_eq!(desk.shell().articles.len(), 1);
    assert!(desk.article().activation.is_some());
}

/// 从右键菜单、别的程序来的：不经过预览，自己开一个窗口；同一个文件再来，提到前面，不开第二份。
#[test]
fn an_article_opens_without_a_preview_and_only_once() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("a.md");
    std::fs::write(&path, "one\n").unwrap();
    let mut main = MainWindow::showing(BrowserViewMode::List, Vec::new());
    main.run(Message::EditArticleRequested(path.clone()));
    work_until(&mut main, |shell| shell.articles.len() == 1);
    assert!(main.browser().preview_engine.preview_window.is_none());
    assert!(main.runtime.app().articles[0].activation.is_none());

    main.run(Message::EditArticleRequested(path));
    work_until(&mut main, |shell| shell.articles[0].activation.is_some());
    assert_eq!(main.runtime.app().articles.len(), 1);
}

/// 刚新建的空文件也能改；改不了的在主窗口里说为什么。
#[test]
fn an_empty_file_opens_and_one_that_is_not_text_says_why() {
    let folder = tempfile::tempdir().unwrap();
    let paths =
        [("empty.md", &b""[..]), ("picture.md", b"\x89PNG\0\0\0")].map(|(name, content)| {
            let path = folder.path().join(name);
            std::fs::write(&path, content).unwrap();
            path
        });
    let mut main = MainWindow::showing(BrowserViewMode::List, Vec::new());
    for path in paths {
        main.run(Message::EditArticleRequested(path));
    }
    work_until(&mut main, |shell| {
        !shell.articles.is_empty() && shell.browser.current_error().is_some()
    });
    let shell = main.runtime.app();
    assert_eq!(shell.articles.len(), 1);
    assert_eq!(shell.articles[0].name(), "empty.md");
    assert!(shell
        .browser
        .current_error()
        .unwrap()
        .contains("picture.md"));
}

/// 调样子用：看着、刚点了编辑（淡到一半）、改过、别处也改过、关窗口在问，各画一张，存到 `TONDO_SHOTS` 指的目录。
#[test]
#[ignore = "调样子时手动跑"]
fn article_shots() {
    let source = "![](red.png)\n\n# 周末去哪 ![天气](https://example.com/weather.svg)\n\n\
                  ![营地](red.png) ![去年的合影](gone.png)\n\n先把**要带的**列出来，晚上再对一遍。\n\n- [x] 帐篷\n- [ ] 手电\n\n\
                  > 山上晚上冷，多带一件。\n\n| 东西 | 几件 |\n| - | - |\n| 水 | 4 |\n| 面包 | 6 |\n\n\
                  ```sh\nrsync -a photos/ /media/usb/photos/\n```\n";
    let dir = crate::tondo_windows::test_window::shots_dir();
    let shot = |desk: &Desk, name: &str| {
        crate::tondo_windows::test_window::save(
            &desk.canvas,
            &dir.join(format!("article-{name}.png")),
        );
    };
    let mut desk = Desk::reading_with_pictures(source);
    shot(&desk, "1-reading");
    desk.ctrl("e");
    desk.work_until(|shell| !shell.articles.is_empty());
    for _ in 0..6 {
        desk.frame();
    }
    shot(&desk, "2-turning");
    desk.settle();
    shot(&desk, "3-editing");
    desk.type_words("改 ");
    shot(&desk, "4-changed");
    desk.ctrl("f");
    desk.type_words("photo");
    shot(&desk, "4-finding");
    desk.key(Key::Escape, None, Modifiers::default());
    std::fs::write(desk.path(), "别处写的").unwrap();
    desk.ctrl("s");
    desk.work_until(|shell| shell.articles[0].problem.is_some());
    desk.settle();
    shot(&desk, "5-changed-elsewhere");
    desk.close();
    shot(&desk, "6-leaving");
}

/// 调样子用：一篇满是 HTML 的说明文件，收着、正展开、展开了、光标在 HTML 里各画一张。
#[test]
#[ignore = "调样子时手动跑"]
fn html_article_shots() {
    let source = "<div align=\"center\">\n  <img src=\"red.png\">\n  <h1>书架</h1>\n  \
                  <p>把散在各处的文件<b>先放在一起</b>，再一次搬走。<br>\n  <a href=\"x\">文档</a> · <a href=\"y\">常见问题</a> · <a href=\"z\">下载</a></p>\n</div>\n\n\
                  按 <kbd>Ctrl</kbd>+<kbd>B</kbd> 打开，水是 H<sub>2</sub>O，平方是 x<sup>2</sup>。\n\n\
                  <details>\n<summary>怎么装</summary>\n\n从包管理器里装：\n\n```sh\nsudo pacman -S shelf\n```\n\n\
                  <details><summary><b>别的系统</b></summary>\n\n- 自己编译\n\n</details>\n\n</details>\n\n\
                  <table>\n  <tr><th>动作</th><th align=\"right\">按键</th></tr>\n  \
                  <tr><td>放进去</td><td><kbd>D</kbd></td></tr>\n  <tr><td>全拿出来</td><td><kbd>Shift</kbd> <kbd>D</kbd></td></tr>\n</table>\n\n\
                  收着的不占地方。\n";
    let dir = crate::tondo_windows::test_window::shots_dir();
    let shot = |desk: &Desk, name: &str| {
        crate::tondo_windows::test_window::save(
            &desk.canvas,
            &dir.join(format!("html-{name}.png")),
        );
    };
    let mut desk = Desk::reading_with_pictures(source);
    shot(&desk, "1-folded");
    let tree = desk.main.runtime.accessibility_tree(desk.window);
    let mut nodes = tree.nodes.iter().map(|(_, node)| node);
    let title = nodes.find(|node| node.label() == Some("怎么装")).unwrap();
    let title = title.bounds().unwrap();
    let (x, y) = (title.x0 + 40.0, title.y0 + 8.0);
    let button = PointerButton::Primary;
    let runtime = &mut desk.main.runtime;
    for event in [
        InputEvent::PointerMoved { x, y },
        InputEvent::PointerPressed { x, y, button },
        InputEvent::PointerReleased { x, y, button },
    ] {
        runtime.input(desk.window, event, &mut WindowRequests::default());
    }
    for _ in 0..4 {
        desk.frame();
    }
    shot(&desk, "2-opening");
    desk.settle();
    shot(&desk, "3-open");
    desk.ctrl("e");
    desk.work_until(|shell| !shell.articles.is_empty());
    desk.settle();
    shot(&desk, "4-editing");
    for _ in 0..3 {
        desk.key(Key::Up, None, Modifiers::default());
        desk.settle();
    }
    shot(&desk, "5-in-html");
}

/// 量耗时：主窗口里十万个文件，改一篇 2 MB 的。看点「编辑」那一下、打第一个字、接着打字、存各要界面线程多久。
/// `cargo test --profile fast -p app-ui --bins editing_costs -- --ignored --nocapture`。
#[test]
#[ignore = "量耗时，手动跑"]
fn editing_costs() {
    let section = |index| {
        format!(
            "## Part {index}\n\n{}\n\n- one\n- two\n\n",
            "some words. ".repeat(40)
        )
    };
    let sections: String = (0..3600).map(section).collect();
    let rows = "some words of code here\n".repeat(8000);
    for source in [sections, format!("top\n\n```\n{rows}```\n")] {
        editing_costs_of(&source);
    }
}

fn editing_costs_of(source: &str) {
    println!("\n{} KB", source.len() / 1024);
    let mut desk = Desk::reading(source.as_bytes());
    desk.main.change(|shell| {
        let entries = (0..100_000).map(|index| {
            let path = PathBuf::from(format!("/files/{index:06}.txt"));
            DirectoryEntry::new(path, FileKind::File, EntryMetadata::default(), false)
        });
        shell.browser.tab_mut().entries = entries.collect::<Vec<_>>().into();
    });
    let took = |what: &str, desk: &mut Desk, act: &mut dyn FnMut(&mut Desk)| {
        let started = Instant::now();
        act(desk);
        let acted = started.elapsed();
        let mut slowest = Duration::ZERO;
        for _ in 0..40 {
            let started = Instant::now();
            desk.frame();
            slowest = slowest.max(started.elapsed());
        }
        println!("{what}：处理 {acted:.2?}，最慢一帧 {slowest:.2?}");
    };
    let press = |letter: &str, modifiers| {
        InputEvent::Key(KeyInput {
            key: Key::Other,
            text: Some(letter.into()),
            modifiers,
        })
    };
    let input = |desk: &mut Desk, event| {
        let runtime = &mut desk.main.runtime;
        runtime.input(desk.window, event, &mut WindowRequests::default());
    };
    input(&mut desk, press("e", CTRL));
    // 等后台读完，但先不让界面线程收。
    std::thread::sleep(Duration::from_millis(50));
    let pause = async { tokio::time::sleep(Duration::from_millis(200)).await };
    desk.shell().executor.block_on(pause);
    took("换成编辑器", &mut desk, &mut |desk| {
        desk.main.woken();
        assert_eq!(desk.shell().articles.len(), 1);
    });
    let typed = |what: &str, letter: &str, desk: &mut Desk| {
        took(what, desk, &mut |desk| {
            input(desk, press(letter, Modifiers::default()));
        });
    };
    typed("第一个字", "a", &mut desk);
    typed("第二个字", "a", &mut desk);
    typed("第三个字", "a", &mut desk);
    let enter = |desk: &mut Desk, modifiers| {
        let enter = KeyInput {
            key: Key::Enter,
            text: None,
            modifiers,
        };
        input(desk, InputEvent::Key(enter));
    };
    let back = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    took("打开查找", &mut desk, &mut |desk| {
        input(desk, press("f", CTRL));
    });
    typed("找「o」", "o", &mut desk);
    typed("找「or」", "r", &mut desk);
    took("下一处", &mut desk, &mut |desk| {
        enter(desk, Modifiers::default());
    });
    took("上一处", &mut desk, &mut |desk| enter(desk, back));
    took("绕到最后一处", &mut desk, &mut |desk| {
        enter(desk, back)
    });
    let handed = |shell: &mut MainShell| shell.articles[0].draft.take_keyboard();
    desk.main.change(handed);
    desk.frame();
    println!("{} 处", desk.article().marked().unwrap().all.len());
    typed("条开着在正文里打字", "a", &mut desk);
    typed("条开着接着打", "a", &mut desk);
    took("按保存", &mut desk, &mut |desk| {
        input(desk, press("s", CTRL));
    });
    desk.saved();
}
