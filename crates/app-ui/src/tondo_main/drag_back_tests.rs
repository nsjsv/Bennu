//! 自己拖着的放回它原来就在的地方：哪也不去，不落到外面那一层。

use std::path::{Path, PathBuf};

use file_core::{DirectoryEntry, EntryMetadata, FileKind};
use tondo::accesskit::Role;
use tondo::{Application, DragOrigin, InputEvent, PointerButton, TransferKinds, WindowRequests};
use tondo_ui::{List, MAIN_WINDOW};

use super::test_window::{Window, EVERY_VIEW};
use super::MainShell;
use crate::model::{BrowserPaneId, BrowserViewMode, ExpandedDirectoryStatus, Message};

fn entry(path: &str, kind: FileKind) -> DirectoryEntry {
    let path = Path::new("/files").join(path);
    DirectoryEntry::new(path, kind, EntryMetadata::default(), false)
}

/// 看着一个文件夹、一个压缩包、一个文件；文件夹和压缩包就地展开着。
fn unfolded(view_mode: BrowserViewMode) -> Window {
    let (trip, bundle) = (
        entry("trip", FileKind::Directory),
        entry("bundle.zip", FileKind::File),
    );
    let loose = entry("loose.txt", FileKind::File);
    let mut window = Window::showing(view_mode, vec![trip.clone(), bundle.clone(), loose]);
    unfold(&mut window, &trip, &["trip/inside.txt", "trip/nested.zip"]);
    unfold(&mut window, &bundle, &["bundle.zip/member.txt"]);
    window
}

fn unfold(window: &mut Window, folder: &DirectoryEntry, inside: &'static [&'static str]) {
    let at = folder.path().to_path_buf();
    window.change(move |shell| {
        shell.dispatch(Message::ListDirectoryToggled(
            BrowserPaneId::PRIMARY,
            at.clone(),
        ));
        let open = &mut shell.browser.tab_mut().expanded_directories;
        let folder = open.get_mut(&at).expect("展开着的才会读");
        let inside = inside.iter().map(|path| entry(path, FileKind::File));
        folder.entries = inside.collect::<Vec<_>>().into();
        folder.status = ExpandedDirectoryStatus::Loaded;
    });
}

/// 列着的 `name` 那几个字中间；地址栏里的同名那一段不算。
fn middle_of(window: &mut Window, name: &str) -> (f64, f64) {
    let lists = window.runtime.bounds_of::<List<MainShell>>(MAIN_WINDOW);
    let tree = window.runtime.accessibility_tree(MAIN_WINDOW);
    let named = (tree.nodes.iter())
        .filter(|(_, node)| node.role() == Role::Label && node.label() == Some(name))
        .filter_map(|(_, node)| node.bounds())
        .map(|shown| ((shown.x0 + shown.x1) / 2.0, (shown.y0 + shown.y1) / 2.0));
    let mut listed = named.filter(|&(x, y)| lists.iter().any(|list| list.contains(x, y)));
    listed.next().expect("列着")
}

/// 点一下 `name`，把它拖起来。
fn drag_up(window: &mut Window, name: &str) {
    let at = middle_of(window, name);
    window.press(at, PointerButton::Primary);
    window.change(|shell| {
        let items = shell.browser.operation_targets();
        shell.drag_out(|browser| browser.drag_from_pane(BrowserPaneId::PRIMARY, items));
    });
}

/// 拖起 `dragged`，停在 `name` 上：放不放得下。
fn lands_on(window: &mut Window, dragged: &str, name: &str) -> bool {
    drag_up(window, dragged);
    let (x, y) = middle_of(window, name);
    let mut requests = WindowRequests::default();
    let over = InputEvent::DragEntered {
        x,
        y,
        offered: TransferKinds::FILES,
        origin: DragOrigin::ThisApp,
    };
    window.runtime.input(MAIN_WINDOW, over, &mut requests);
    window.send(InputEvent::DragLeft);
    requests.accept_drop.is_some()
}

#[test]
fn a_file_dragged_back_onto_its_open_folder_goes_nowhere() {
    for view_mode in EVERY_VIEW {
        if matches!(
            view_mode,
            BrowserViewMode::Columns | BrowserViewMode::Gallery
        ) {
            continue;
        }
        let mut window = unfolded(view_mode);
        for back in ["trip", "inside.txt", "nested.zip"] {
            let lands = lands_on(&mut window, "inside.txt", back);
            assert!(!lands, "{view_mode:?} {back}");
        }
        for back in ["bundle.zip", "member.txt"] {
            let lands = lands_on(&mut window, "member.txt", back);
            assert!(!lands, "{view_mode:?} {back}");
        }
        assert!(
            !lands_on(&mut window, "loose.txt", "member.txt"),
            "压缩包里放不进"
        );
        for (dragged, elsewhere) in [
            ("inside.txt", "loose.txt"),
            ("inside.txt", "bundle.zip"),
            ("member.txt", "inside.txt"),
            ("loose.txt", "trip"),
            ("loose.txt", "nested.zip"),
        ] {
            let lands = lands_on(&mut window, dragged, elsewhere);
            assert!(lands, "{view_mode:?} {dragged} {elsewhere}");
        }
    }
}

/// 分栏里右边那一栏的文件，拖回左边它自己的文件夹上。
#[test]
fn a_file_dragged_back_from_its_column_goes_nowhere() {
    let trip = entry("trip", FileKind::Directory);
    let loose = entry("loose.txt", FileKind::File);
    let mut window = Window::showing(BrowserViewMode::Columns, vec![trip.clone(), loose]);
    let at = middle_of(&mut window, "trip");
    window.press(at, PointerButton::Primary);
    window.read(&trip, "inside.txt");

    assert!(!lands_on(&mut window, "inside.txt", "trip"));
    assert!(lands_on(&mut window, "inside.txt", "loose.txt"));
}

/// 展开的文件夹里的压缩包和文件一样：放在它上面是放进那个文件夹，不是外面那一层。
#[test]
fn a_drop_on_an_archive_in_an_open_folder_lands_beside_it() {
    let root = tempfile::tempdir().expect("临时目录");
    let root = root.path().canonicalize().expect("临时目录的真实路径");
    let trip = root.join("trip");
    std::fs::create_dir(&trip).expect("建文件夹");
    for file in [root.join("loose.txt"), trip.join("nested.zip")] {
        std::fs::write(file, "").expect("写文件");
    }
    let mut window = Window::showing(BrowserViewMode::List, Vec::new());
    window.open_folder(root.clone());
    window.work_until(|browser| browser.tab().whole_shown_listing().is_some());
    let opened: PathBuf = trip.clone();
    window.begin(move |shell| {
        shell.dispatch(Message::ListDirectoryToggled(
            BrowserPaneId::PRIMARY,
            opened,
        ));
    });
    window.work_until(|browser| {
        let opened = browser.tab().expanded_directories.get(&trip);
        opened.is_some_and(|opened| matches!(opened.status, ExpandedDirectoryStatus::Loaded))
    });
    window.settle();

    drag_up(&mut window, "loose.txt");
    let (x, y) = middle_of(&mut window, "nested.zip");
    let transfer = desktop_linux::file_uris(&[root.join("loose.txt")]);
    window.send(InputEvent::Dropped {
        x,
        y,
        transfer: Ok(tondo::Transfer::Files(transfer.into())),
        origin: DragOrigin::ThisApp,
    });
    window.work_until(|_| trip.join("loose.txt").exists());
}
