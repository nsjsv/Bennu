//! 落到工具栏按钮上：应用里拖的和别的程序拖进来的走同一条路，当作选中这些文件再按它。

use std::path::PathBuf;

use super::*;
use crate::app::selection::{listed_entry, listed_file};
use crate::app::task_driving_tests::drive;
use crate::config;
use crate::model::{BrowserPaneId, FileDropTarget};
use crate::shortcuts::{ShortcutAction, ShortcutTarget};

#[tokio::test]
async fn files_dropped_on_a_toolbar_button_are_what_it_acts_on_wherever_they_come_from() {
    let directory = tempfile::tempdir().unwrap();
    let report = directory.path().join("report.txt");
    let bundle = directory.path().join("bundle.zip");
    std::fs::write(&report, b"data").unwrap();
    std::fs::write(&bundle, b"zip").unwrap();
    let inside = bundle.join("inside.txt");
    let edit_tags =
        FileDropTarget::ToolbarButton(ShortcutTarget::Builtin(ShortcutAction::EditTags));
    let dropped_from: [&dyn Fn(&mut FileBrowser) -> Task<Message>; 2] = [
        &|browser| {
            let mut items = listed_file(&report);
            items.push(&vec![listed_entry(&inside)].into(), 0..1);
            browser.drag_from_pane(BrowserPaneId::PRIMARY, items);
            browser.accept_own_drag(edit_tags.clone())
        },
        &|browser| {
            let addresses = desktop_linux::file_uris(&[report.clone(), inside.clone()]);
            let files = Ok(tondo::Transfer::Files(addresses.into()));
            browser.accept_drop(edit_tags.clone(), files, tondo::DragOrigin::OtherApp)
        },
    ];

    for dropped in dropped_from {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        let landing = dropped(&mut browser);
        drive(&mut browser, landing).await;

        // 压缩包里的成员不是真文件，没进来。
        assert_eq!(
            browser
                .tag_editor
                .as_ref()
                .map(|editor| editor.targets.clone()),
            Some([PathBuf::from(&report)].into())
        );
        assert!(browser.operation_queue.tasks().is_empty());
    }
}
