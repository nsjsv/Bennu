use std::time::Instant;

use tokio_util::sync::CancellationToken;

use super::*;
use crate::FileOperationEvent;

/// 一项只要几微秒的任务（这里是永久删除几千个空文件）：进度按间隔发，不是每项一条；最后一条是
/// 全部做完。每项一条时，10 万项的回收站撤销让界面卡了 30 秒。
#[tokio::test]
async fn a_task_of_many_quick_items_reports_progress_at_intervals_and_ends_complete() {
    const ITEMS: usize = 3_000;
    let directory = tempfile::tempdir().unwrap();
    let paths: Vec<PathBuf> = (0..ITEMS)
        .map(|index| directory.path().join(format!("{index}.txt")))
        .collect();
    for path in &paths {
        std::fs::write(path, b"").unwrap();
    }
    let (output, mut received) = tokio::sync::mpsc::channel(crate::FILE_OPERATION_EVENT_CAPACITY);
    let collect = tokio::spawn(async move {
        let mut counts = Vec::new();
        while let Some(event) = received.recv().await {
            if let FileOperationEvent::Progressed {
                update: FileOperationProgressUpdate::IndeterminateItems { completed, total },
                ..
            } = event
            {
                counts.push((completed, total));
            }
        }
        counts
    });

    let started = Instant::now();
    run_queued_delete_permanently(
        paths,
        FileOperationControls::running(CancellationToken::new()),
        7,
        &output,
    )
    .await
    .unwrap();
    let elapsed = started.elapsed();
    drop(output);
    let counts = collect.await.unwrap();

    assert_eq!(counts.last(), Some(&(ITEMS, ITEMS)));
    let allowed = 2 + (elapsed.as_millis() / BYTE_PROGRESS_UI_INTERVAL.as_millis()) as usize;
    assert!(
        counts.len() <= allowed,
        "{} progress messages in {elapsed:?}",
        counts.len()
    );
    assert!(directory.path().read_dir().unwrap().next().is_none());
}
