//! 几万个文件真的搬一趟、撤销、复制一份、删掉，看着列表：每条消息、每次重建占界面线程多久。

use std::path::{Path, PathBuf};
use std::time::Instant;

use tondo::{DragOrigin, InputEvent, Key, KeyInput, Modifiers};

use super::test_window::Window;
use crate::model::{BrowserPaneId, BrowserViewMode, FileDropTarget, Message, NavigationMode};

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

/// 只有优化构建的耗时有意义，平时不跑。放在内存盘上，不写硬盘：`TMPDIR=/dev/shm FILE_MANAGER_SLOW_UI_TRACE=1 cargo
/// test --profile fast -p app-ui --bin app-ui -- --ignored --nocapture moving_forty_thousand`，超过一帧的一行行打出来。
#[test]
#[ignore = "只在优化构建里量"]
fn moving_forty_thousand_files_there_and_back() {
    const COUNT: usize = 40_000;
    let root = tempfile::tempdir().expect("临时目录");
    let root = root.path().canonicalize().expect("临时目录的真实路径");
    let (from, to) = (root.join("from"), root.join("to"));
    std::fs::create_dir(&from).expect("建文件夹");
    std::fs::create_dir(&to).expect("建文件夹");
    for index in 0..COUNT {
        std::fs::write(from.join(format!("file-{index:05}.txt")), "").expect("写文件");
    }
    let mut window = Window::showing(BrowserViewMode::List, Vec::new());
    let open = |window: &mut Window, folder: &PathBuf| {
        let folder = folder.clone();
        window.begin(move |shell| {
            let _runtime = shell.executor.enter();
            let opened = shell
                .browser
                .navigate_to(folder, NavigationMode::RecordHistory);
            shell.spawn(opened);
        });
    };
    // 第 `tasks` 件文件操作做完、列表里剩 `count` 个。
    let step = |window: &mut Window, name: &str, tasks: usize, folder: &Path, count: usize| {
        let started = Instant::now();
        window.work_until(|browser| {
            let queue = &browser.operation_queue;
            let finished = queue.tasks().len() == tasks && !queue.has_active_task();
            finished && browser.tab().entries.len() == count
        });
        eprintln!("== {name} {:.0?}，{} 个", started.elapsed(), listed(folder));
        window.settle();
    };
    let drop_into = |window: &mut Window, folder: &PathBuf| {
        let target = FileDropTarget::Directory(folder.clone());
        window.begin(move |shell| {
            let items = shell.browser.operation_targets();
            let dragged =
                shell.drag_out(|browser| browser.drag_from_pane(BrowserPaneId::PRIMARY, items));
            shell.dispatch(Message::Dropped(target, Ok(dragged), DragOrigin::ThisApp));
        });
    };

    eprintln!("== 打开");
    open(&mut window, &from);
    step(&mut window, "打开了", 0, &from, COUNT);
    window.send(ctrl("a"));
    drop_into(&mut window, &to);
    step(&mut window, "搬走了", 1, &to, 0);
    window.send(ctrl("z"));
    step(&mut window, "撤销了", 2, &from, COUNT);
    window.send(ctrl("a"));
    window.run(Message::KeyboardModifiersChanged(
        bennu_ui_types::keyboard::Modifiers::CTRL,
    ));
    drop_into(&mut window, &to);
    step(&mut window, "复制了", 3, &to, COUNT);
    window.send(ctrl("a"));
    window.input(InputEvent::Key(KeyInput {
        key: Key::Delete,
        text: None,
        modifiers: Modifiers {
            shift: true,
            ..Modifiers::default()
        },
    }));
    window.begin(|shell| shell.dispatch(Message::DestructiveActionConfirmed));
    step(&mut window, "删掉了", 4, &from, 0);
}
