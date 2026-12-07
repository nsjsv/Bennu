//! 落到工具栏按钮上：应用里拖的和别的程序拖进来的走同一条路，当作选中这些文件再按它。

use std::path::PathBuf;

use super::*;
use crate::app::task_driving_tests::drive;
use crate::config;
use crate::model::{FileDropOrigin, FileDropTarget, InternalFileDragSnapshot};
use crate::shortcuts::{ShortcutAction, ShortcutTarget};

#[tokio::test]
async fn files_dropped_on_a_toolbar_button_are_what_it_acts_on_wherever_they_come_from() {
    let directory = tempfile::tempdir().unwrap();
    let report = directory.path().join("report.txt");
    let bundle = directory.path().join("bundle.zip");
    std::fs::write(&report, b"data").unwrap();
    std::fs::write(&bundle, b"zip").unwrap();
    let dragged = vec![report.clone(), bundle.join("inside.txt")];
    let edit_tags = Some(FileDropTarget::ToolbarButton(ShortcutTarget::Builtin(
        ShortcutAction::EditTags,
    )));

    for origin in [
        FileDropOrigin::Internal(InternalFileDragSnapshot {
            source_session_id: None,
            access: desktop_linux::FileAccess::Own,
            sources: dragged.clone(),
            bookmark_source: None,
        }),
        FileDropOrigin::External,
    ] {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        let landing = browser.dispatch_file_drop(origin, edit_tags.clone(), dragged.clone());
        drive(&mut browser, landing).await;

        // 压缩包里的成员不是真文件，没进来。
        assert_eq!(
            browser
                .tag_editor
                .as_ref()
                .map(|editor| editor.targets.clone()),
            Some(vec![PathBuf::from(&report)])
        );
        assert!(browser.operation_queue.tasks().is_empty());
    }
}
