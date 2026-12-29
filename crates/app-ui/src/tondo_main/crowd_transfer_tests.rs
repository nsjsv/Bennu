//! 几万个文件真的做一遍，看着列表：每条消息、每次重建占界面线程多久。
//!
//! 只有优化构建的耗时有意义，平时不跑。放在内存盘上，不写硬盘：`TMPDIR=/dev/shm XDG_DATA_HOME=/dev/shm/data
//! FILE_MANAGER_SLOW_UI_TRACE=1 cargo test --profile fast -p app-ui --bin app-ui -- --ignored --nocapture
//! forty_thousand`，超过一帧的一行行打出来。

use std::path::Path;
use std::time::Instant;

use tondo::{DragOrigin, InputEvent, Key, KeyInput, Modifiers, Transfer};

use desktop_linux::FileClipboardOperation;

use super::test_window::Window;
use crate::app::FileBrowser;
use crate::model::{
    BatchRenameMessage, BatchRenameRuleKind, BrowserPaneId, BrowserViewMode, FileDropTarget,
    Message, NavigationMode,
};

const COUNT: usize = 40_000;

fn ctrl(letter: &str) -> InputEvent {
    InputEvent::Key(KeyInput {
        key: Key::Other,
        text: Some(letter.to_owned()),
        modifiers: Modifiers {
            ctrl: true,
            ..Modifiers::default()
        },
    })
}

fn listed(folder: &Path) -> usize {
    std::fs::read_dir(folder).expect("读文件夹").count()
}

/// 有 [`COUNT`] 个文件的文件夹，和看着它的窗口。
fn window_on_a_crowd(from: &Path) -> Window {
    std::fs::create_dir(from).expect("建文件夹");
    for index in 0..COUNT {
        std::fs::write(from.join(format!("file-{index:05}.txt")), "").expect("写文件");
    }
    let mut window = Window::showing(BrowserViewMode::List, Vec::new());
    let folder = from.to_path_buf();
    eprintln!("== 打开");
    window.begin(move |shell| {
        let _runtime = shell.executor.enter();
        let opened = shell
            .browser
            .navigate_to(folder, NavigationMode::RecordHistory);
        shell.spawn(opened);
    });
    wait_until_done(&mut window, "打开了", 0, COUNT);
    window
}

/// 等到第 `tasks` 件文件操作做完、列表里剩 `count` 个。
fn wait_until_done(window: &mut Window, name: &str, tasks: usize, count: usize) {
    let started = Instant::now();
    let done = |browser: &FileBrowser| {
        let queue = &browser.operation_queue;
        let finished = queue.tasks().len() == tasks && !queue.has_active_task();
        finished && browser.tab().entries.len() == count
    };
    let mut frames = Vec::new();
    window.work_and_draw_until(done, |window| {
        let started = Instant::now();
        window.frame();
        frames.push(started.elapsed());
    });
    frames.sort();
    eprintln!(
        "== {name} {:.0?}，画了 {} 帧，中间的 {:.1?}，最慢的 {:.1?}",
        started.elapsed(),
        frames.len(),
        frames[frames.len() / 2],
        frames[frames.len() - 1],
    );
    window.settle();
}

fn drop_into(window: &mut Window, folder: &Path) {
    let target = FileDropTarget::Directory(folder.to_path_buf());
    window.begin(move |shell| {
        let items = shell.browser.operation_targets();
        let dragged =
            shell.drag_out(|browser| browser.drag_from_pane(BrowserPaneId::PRIMARY, items));
        shell.dispatch(Message::Dropped(target, Ok(dragged), DragOrigin::ThisApp));
    });
}

fn delete(shift: bool) -> InputEvent {
    InputEvent::Key(KeyInput {
        key: Key::Delete,
        text: None,
        modifiers: Modifiers {
            shift,
            ..Modifiers::default()
        },
    })
}

#[test]
#[ignore = "只在优化构建里量"]
fn moving_forty_thousand_files_there_and_back() {
    let root = tempfile::tempdir().expect("临时目录");
    let root = root.path().canonicalize().expect("临时目录的真实路径");
    let (from, to) = (root.join("from"), root.join("to"));
    std::fs::create_dir(&to).expect("建文件夹");
    let mut window = window_on_a_crowd(&from);
    window.send(ctrl("a"));
    drop_into(&mut window, &to);
    wait_until_done(&mut window, "搬走了", 1, 0);
    assert_eq!(listed(&to), COUNT);
    window.send(ctrl("z"));
    wait_until_done(&mut window, "撤销了", 2, COUNT);
    window.send(ctrl("a"));
    window.run(Message::KeyboardModifiersChanged(
        bennu_ui_types::keyboard::Modifiers::CTRL,
    ));
    drop_into(&mut window, &to);
    wait_until_done(&mut window, "复制了", 3, COUNT);
    assert_eq!(listed(&to), COUNT);
    window.send(ctrl("a"));
    window.input(delete(true));
    window.work_until(|browser| browser.destructive_action_confirmation.is_some());
    window.begin(|shell| shell.dispatch(Message::DestructiveActionConfirmed));
    wait_until_done(&mut window, "删掉了", 4, 0);
    assert_eq!(listed(&from), 0);
}

#[test]
#[ignore = "只在优化构建里量"]
fn renaming_trashing_and_duplicating_forty_thousand_files() {
    let root = tempfile::tempdir().expect("临时目录");
    let root = root.path().canonicalize().expect("临时目录的真实路径");
    let (from, to) = (root.join("from"), root.join("to"));
    std::fs::create_dir(&to).expect("建文件夹");
    let mut window = window_on_a_crowd(&from);

    window.send(ctrl("a"));
    window.run(Message::BatchRename(BatchRenameMessage::OpenSelected));
    let add = BatchRenameMessage::AddRuleSelected(BatchRenameRuleKind::Insert);
    window.run(Message::BatchRename(add));
    let state = window.browser().batch_rename.as_ref().expect("开着");
    let typed = BatchRenameMessage::InsertTextChanged(state.draft.rules[0].id, "new-".to_owned());
    window.run(Message::BatchRename(typed));
    window.begin(|shell| shell.dispatch(Message::BatchRename(BatchRenameMessage::Apply)));
    wait_until_done(&mut window, "改名了", 1, COUNT);
    assert!(from.join("new-file-00000.txt").exists());
    window.send(ctrl("z"));
    wait_until_done(&mut window, "改回去了", 2, COUNT);
    assert!(from.join("file-00000.txt").exists());

    window.send(ctrl("a"));
    window.input(delete(false));
    wait_until_done(&mut window, "放进回收站了", 3, 0);
    window.send(ctrl("z"));
    wait_until_done(&mut window, "拿回来了", 4, COUNT);

    // 别的程序拖来的：一大串地址。
    let addresses =
        (0..COUNT).map(|index| format!("file://{}/file-{index:05}.txt", from.display()));
    let addresses: Vec<String> = addresses.collect();
    let target = FileDropTarget::Directory(to.clone());
    window.begin(move |shell| {
        let files = Ok(Transfer::Files(addresses.into()));
        shell.dispatch(Message::Dropped(target, files, DragOrigin::OtherApp));
    });
    window.work_until(|browser| browser.file_drop_prompt.is_some());
    window.begin(|shell| {
        let copy = Message::FileDropOperationSelected(FileClipboardOperation::Copy);
        shell.dispatch(copy);
    });
    wait_until_done(&mut window, "别的程序拖来的放好了", 5, COUNT);
    assert_eq!(listed(&to), COUNT);

    window.send(ctrl("a"));
    window.input(ctrl("d"));
    wait_until_done(&mut window, "各复制一份了", 6, 2 * COUNT);
    window.send(ctrl("z"));
    wait_until_done(&mut window, "各复制的一份撤销了", 7, COUNT);
}

#[test]
#[ignore = "只在优化构建里量"]
fn the_trash_with_forty_thousand_files_in_it() {
    let root = tempfile::tempdir().expect("临时目录");
    let root = root.path().canonicalize().expect("临时目录的真实路径");
    let from = root.join("from");
    let mut window = window_on_a_crowd(&from);
    window.send(ctrl("a"));
    window.input(delete(false));
    wait_until_done(&mut window, "放进回收站了", 1, 0);
    window.begin(|shell| shell.dispatch(Message::TrashOpened));
    wait_until_done(&mut window, "看着回收站", 1, COUNT);
    window.send(ctrl("a"));
    window.begin(|shell| shell.dispatch(Message::RestoreSelected));
    wait_until_done(&mut window, "从回收站里放回去了", 2, 0);
    assert_eq!(listed(&from), COUNT);
}

/// 手机一次选了十万张照片发来：确认弹窗开着时画一帧多久。
#[test]
#[ignore = "measures time"]
fn asking_about_many_incoming_files_costs() {
    let mut window = Window::showing(BrowserViewMode::List, Vec::new());
    let request = local_send::ReceiveEvent::IncomingRequest {
        device: crate::app::transfer::tests::sample_device("phone"),
        session_id: "s".to_owned(),
        files: (0..100_000)
            .map(|index| local_send::FileMetadata {
                id: index.to_string(),
                file_name: format!("IMG_{index:06}.jpg"),
                size: 3_000_000,
                file_type: None,
                sha256: None,
                preview: None,
            })
            .collect(),
    };
    let asked = Instant::now();
    window.run(Message::Transfer(
        crate::app::transfer::TransferMessage::ReceiveEvent(request),
    ));
    window.frame();
    println!("弹出来 {:?}", asked.elapsed());
    window.settle();
    let drawn = Instant::now();
    for _ in 0..20 {
        window.change(|_| {});
        window.frame();
    }
    println!("之后每一下 {:?}", drawn.elapsed() / 20);
}
