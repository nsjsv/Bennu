use file_core::{Tag, TagChange, TagColor, TagEdit, TagName};
use tokio_util::sync::CancellationToken;

use super::super::run_file_operation;
use super::*;
use crate::{QueuedFileOperation, RunningFileOperation};

async fn run(operation: QueuedFileOperation) -> FileOperationCompletion {
    let (events, _received) = tokio::sync::mpsc::channel(crate::FILE_OPERATION_EVENT_CAPACITY);
    let task = RunningFileOperation {
        id: 1,
        operation: Arc::new(operation),
        controls: FileOperationControls::running(CancellationToken::new()),
    };
    run_file_operation(task, events).await
}

/// 一个文件改不了不拦别的；改成的那些能照记着的退回去。
#[tokio::test]
async fn a_file_that_fails_does_not_stop_the_others_and_the_rest_can_be_undone() {
    let directory = tempfile::tempdir().unwrap();
    let missing = directory.path().join("missing");
    let paths = [
        directory.path().join("a"),
        missing,
        directory.path().join("b"),
    ];
    for path in [&paths[0], &paths[2]] {
        std::fs::write(path, b"").unwrap();
    }
    let red = Tag {
        name: TagName::parse("工作").unwrap(),
        color: TagColor::Red,
    };
    let add = QueuedFileOperation::ChangeTags {
        paths: paths.to_vec().into(),
        change: TagChange::Edits(vec![TagEdit::Add(red.clone())]),
    };
    let FileOperationCompletion::Failed {
        partial_outcome: FileOperationOutcome::TagsChanged { changes },
        ..
    } = run(add).await
    else {
        panic!("有一个没改成");
    };
    assert_eq!(file_core::read_tags(&paths[2]).unwrap(), [red]);

    let undo = QueuedFileOperation::ReplayTags {
        changes: changes.into_iter().map(FileTagChange::reversed).collect(),
    };
    let FileOperationCompletion::Succeeded(FileOperationOutcome::TagsChanged { changes }) =
        run(undo).await
    else {
        panic!("都退回去了");
    };
    assert_eq!(changes.len(), 2);
    assert_eq!(file_core::read_tags(&paths[0]).unwrap(), []);
}
