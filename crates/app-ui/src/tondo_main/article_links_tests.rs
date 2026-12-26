//! 预览窗口、编辑窗口里点文章的链接：本机的在主窗口里找给人看，打不开的说一声；拖进来的文件写成 Markdown。

use desktop_linux::DesktopActivationEvent;
use tondo::{DragOrigin, Transfer};

use super::*;

const LINKED: &[u8] = b"First\n\n[Red](red.png) picture\n\n[Gone](gone.md) file\n";

/// 写着 `words` 的那段开头几个字上面。
fn start_of(desk: &mut Desk, words: &str) -> (f64, f64) {
    let tree = desk.main.runtime.accessibility_tree(desk.window);
    let mut nodes = tree.nodes.iter().map(|(_, node)| node);
    let paragraph = nodes.find(|node| {
        node.role() == Role::Paragraph && node.label().is_some_and(|label| label == words)
    });
    let bounds = paragraph.and_then(|node| node.bounds());
    let bounds = bounds.unwrap_or_else(|| panic!("没有「{words}」"));
    (bounds.x0 + 8.0, bounds.y0 + 10.0)
}

fn follow(desk: &mut Desk, words: &str) {
    let (x, y) = start_of(desk, words);
    let button = PointerButton::Primary;
    desk.send(InputEvent::PointerMoved { x, y });
    desk.send(InputEvent::PointerPressed { x, y, button });
    desk.send(InputEvent::PointerReleased { x, y, button });
}

#[test]
fn a_link_shows_the_file_in_the_main_window_and_one_that_leads_nowhere_says_so() {
    for mut desk in [Desk::reading(LINKED), Desk::editing(LINKED)] {
        follow(&mut desk, "Gone file");
        let started = Instant::now();
        while !desk.told("can't be found") {
            assert!(started.elapsed() < Duration::from_secs(5), "没说打不开");
            desk.work_a_while();
        }
        follow(&mut desk, "Red picture");
        let picture = desk.folder.path().join("red.png");
        // 测试里没有启动位置，主窗口要去的地方先排着。
        desk.work_until(|shell| !shell.browser.waiting_activations().is_empty());
        let [DesktopActivationEvent::MergeWorkspace(workspace, _)] =
            desk.shell().browser.waiting_activations()
        else {
            panic!("不是去一个地方");
        };
        let [tab] = workspace.tabs() else {
            panic!("不止一个标签");
        };
        assert_eq!(tab.directory(), desk.folder.path());
        assert_eq!(tab.selected_paths(), [picture]);
    }
}

#[test]
fn files_dropped_on_the_page_become_markdown() {
    let mut desk = Desk::editing(b"First\n\nLast\n");
    let (x, y) = start_of(&mut desk, "Last");
    let address = |name: &str| format!("file://{}", desk.folder.path().join(name).display());
    let files = vec![address("red.png"), address("two%20words.txt")];
    desk.send(InputEvent::Dropped {
        x: x - 8.0,
        y,
        transfer: Ok(Transfer::Files(files.into())),
        origin: DragOrigin::OtherApp,
    });
    assert_eq!(
        desk.article().draft.text(),
        "First\n\n![red](red.png)\n[two words.txt](two%20words.txt)Last\n"
    );
}
