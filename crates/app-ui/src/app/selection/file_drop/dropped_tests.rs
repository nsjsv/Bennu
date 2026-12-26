//! Tondo 画的窗口交来的放下：地址在这里解析。别的程序拖来的放进文件夹问移动还是复制，自己窗口里拖的按修饰键
//! 直接移动、复制；解析不了的不动文件、说出来。

use std::path::{Path, PathBuf};

use tondo::{DragOrigin, Transfer};

use super::*;
use crate::config;
use crate::model::{FileDropTarget, Message};
use crate::app::task_driving_tests::drive;

#[test]
fn files_dropped_into_a_folder_ask_whether_to_move_or_copy() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());

    drop(browser.update(Message::Dropped(
        FileDropTarget::Directory(PathBuf::from("/workspace/inbox")),
        Ok(Transfer::Files(vec![
            "file:///home/me/a%20b.txt".to_owned(),
        ])),
        DragOrigin::OtherApp,
    )));

    let prompt = browser.file_drop_prompt.as_ref().expect("问移动还是复制");
    assert_eq!(prompt.paste_directory, PathBuf::from("/workspace/inbox"));
    assert_eq!(prompt.paths, vec![PathBuf::from("/home/me/a b.txt")]);
}

#[test]
fn a_drop_that_is_not_local_files_moves_nothing() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());

    drop(browser.update(Message::Dropped(
        FileDropTarget::Directory(PathBuf::from("/workspace/inbox")),
        Ok(Transfer::Files(vec![
            "https://example.com/a.txt".to_owned(),
        ])),
        DragOrigin::OtherApp,
    )));

    assert!(browser.file_drop_prompt.is_none());
    assert!(browser.operation_queue.tasks().is_empty());
    assert!(browser.current_error_notification().is_some());
}

#[tokio::test]
async fn files_dragged_inside_the_window_move_without_asking_and_copy_with_ctrl() {
    let root = tempfile::tempdir().expect("临时目录");
    let root = root.path().canonicalize().expect("临时目录的真实路径");
    let inbox = root.join("inbox");
    std::fs::write(root.join("a.txt"), "a").expect("写源文件");
    std::fs::create_dir(&inbox).expect("建目标文件夹");
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let dropped = |browser: &mut FileBrowser, file: PathBuf, into: &Path| {
        let dragged = browser.drag_from_pane(crate::model::BrowserPaneId::PRIMARY, vec![file]);
        let target = FileDropTarget::Directory(into.to_path_buf());
        browser.update(Message::Dropped(target, Ok(dragged), DragOrigin::ThisApp))
    };

    let moved = dropped(&mut browser, root.join("a.txt"), &inbox);
    assert!(browser.file_drop_prompt.is_none(), "自己拖的不问");
    drive(&mut browser, moved).await;
    assert!(!root.join("a.txt").exists() && inbox.join("a.txt").exists());

    drop(browser.update(Message::KeyboardModifiersChanged(
        bennu_ui_types::keyboard::Modifiers::CTRL,
    )));
    let copied = dropped(&mut browser, inbox.join("a.txt"), &root);
    drive(&mut browser, copied).await;
    assert!(root.join("a.txt").exists() && inbox.join("a.txt").exists());
}

/// 自己拖着的（a 文件夹和 f.txt）放不进 a 自己、a 里面、它们原来就在的 /w；别的文件夹放得进。拖着的时候选中了别的
/// 也一样。
#[test]
fn an_own_drag_never_lands_in_itself_inside_itself_or_where_it_already_is() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let entry = |name: &str, kind| {
        file_core::DirectoryEntry::new(
            PathBuf::from("/w").join(name),
            kind,
            file_core::EntryMetadata::default(),
            false,
        )
    };
    let entries: crate::model::DirectoryEntrySnapshot = vec![
        entry("a", file_core::FileKind::Directory),
        entry("b", file_core::FileKind::Directory),
        entry("f.txt", file_core::FileKind::File),
    ]
    .into();
    let entries = entries.in_directory(Path::new("/w"));
    browser.tab_mut().entries = entries.clone();
    let dragged = ["/w/a", "/w/f.txt"].map(PathBuf::from).to_vec();
    browser.drag_from_pane(crate::model::BrowserPaneId::PRIMARY, dragged);
    let selected = &mut browser.tab_mut().selected_paths;
    selected.select_indices(&entries, [1]);

    let fits = |path: &str| browser.own_drag_fits_into(Path::new(path));
    assert!(fits("/w/b"));
    assert!(!fits("/w/a"), "它自己");
    assert!(!fits("/w/a/inner"), "它里面");
    assert!(!fits("/w"), "原来就在的");
}

/// 拖着在文件夹上停住：列表里走进去，分栏里在右边开出它那一栏（接着往里拖）。
#[tokio::test]
async fn resting_on_a_folder_goes_in_and_columns_open_it_beside() {
    let root = tempfile::tempdir().expect("临时目录");
    let root = root.path().canonicalize().expect("临时目录的真实路径");
    let inner = root.join("inner");
    std::fs::create_dir(&inner).expect("建文件夹");
    for mode in [
        crate::model::BrowserViewMode::List,
        crate::model::BrowserViewMode::Columns,
    ] {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        let opened = browser.navigate_to(root.clone(), crate::model::NavigationMode::RecordHistory);
        drive(&mut browser, opened).await;
        browser.tab_mut().choose_view_mode(mode);

        let rested = browser.update(Message::DragRestedOnFolder(
            crate::model::BrowserPaneId::PRIMARY,
            inner.clone(),
        ));
        drive(&mut browser, rested).await;

        let tab = browser.tab();
        match mode {
            crate::model::BrowserViewMode::Columns => {
                assert_eq!(tab.current_directory(), Some(root.as_path()));
                assert_eq!(
                    tab.deepest_open_column_directory.as_deref(),
                    Some(inner.as_path())
                );
            }
            crate::model::BrowserViewMode::List
            | crate::model::BrowserViewMode::Icons
            | crate::model::BrowserViewMode::Gallery => {
                assert_eq!(tab.current_directory(), Some(inner.as_path()));
            }
        }
    }
}

/// 停住打开了文件夹再放进去：这时看着的是那个文件夹里面，选中的也得是里面的东西，不能还是文件夹自己（按回车会
/// 拿默认程序把它另开一个窗口）。
#[tokio::test]
async fn a_drop_into_the_folder_opened_by_resting_leaves_nothing_outside_it_selected() {
    let root = tempfile::tempdir().expect("临时目录");
    let root = root.path().canonicalize().expect("临时目录的真实路径");
    let inner = root.join("inner");
    std::fs::create_dir(&inner).expect("建文件夹");
    std::fs::write(root.join("a.txt"), "a").expect("写源文件");
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let opened = browser.navigate_to(root.clone(), crate::model::NavigationMode::RecordHistory);
    drive(&mut browser, opened).await;
    browser
        .tab_mut()
        .choose_view_mode(crate::model::BrowserViewMode::List);
    browser.select_path(root.join("a.txt"));
    let dragged = browser.drag_from_pane(
        crate::model::BrowserPaneId::PRIMARY,
        vec![root.join("a.txt")],
    );

    let rested = browser.update(Message::DragRestedOnFolder(
        crate::model::BrowserPaneId::PRIMARY,
        inner.clone(),
    ));
    drive(&mut browser, rested).await;
    let dropped = browser.update(Message::Dropped(
        FileDropTarget::Directory(inner.clone()),
        Ok(dragged),
        DragOrigin::ThisApp,
    ));
    drive(&mut browser, dropped).await;

    let tab = browser.tab();
    assert!(inner.join("a.txt").exists());
    let selected = tab.selected.as_deref();
    assert!(
        selected.is_none_or(|path| path.starts_with(&inner) && path != inner),
        "{selected:?}"
    );
}

/// 自己拖着一个还没收藏的文件夹放在收藏的缝里：插成那个位置上的新收藏。拖着的是文件、拖了两个、已经收藏了的
/// 都插不进。
#[test]
fn an_own_drag_of_one_new_folder_becomes_a_favorite_where_it_is_dropped() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let entry = |name: &str, kind| {
        file_core::DirectoryEntry::new(
            PathBuf::from("/w").join(name),
            kind,
            file_core::EntryMetadata::default(),
            false,
        )
    };
    let entries: crate::model::DirectoryEntrySnapshot = vec![
        entry("a", file_core::FileKind::Directory),
        entry("b", file_core::FileKind::Directory),
        entry("f.txt", file_core::FileKind::File),
    ]
    .into();
    let entries = entries.in_directory(Path::new("/w"));
    browser.tab_mut().entries = entries.clone();
    let drag = |browser: &mut FileBrowser, chosen: &[usize]| {
        let paths = chosen.iter().map(|index| entries[*index].path());
        let paths = paths.map(Path::to_path_buf).collect();
        browser.drag_from_pane(crate::model::BrowserPaneId::PRIMARY, paths)
    };
    let makes_favorite = |browser: &mut FileBrowser, chosen: &[usize]| {
        drag(browser, chosen);
        browser.own_drag_makes_favorite()
    };
    assert!(!makes_favorite(&mut browser, &[2]), "文件");
    assert!(!makes_favorite(&mut browser, &[0, 1]), "两个");
    assert!(makes_favorite(&mut browser, &[0]));

    let dragged = drag(&mut browser, &[0]);
    drop(browser.update(Message::Dropped(
        FileDropTarget::SidebarBookmarkSlot(crate::model::SidebarBookmarkDropSlot::Insert {
            index: 0,
        }),
        Ok(dragged),
        DragOrigin::ThisApp,
    )));

    assert_eq!(
        browser.sidebar_favorite_locations()[0].path,
        PathBuf::from("/w/a")
    );
    assert!(!makes_favorite(&mut browser, &[0]), "已经收藏了");
}
