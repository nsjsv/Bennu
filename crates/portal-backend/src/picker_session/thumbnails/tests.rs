use super::*;
use crate::dbus_file_chooser::PickerResolution;
use crate::picker_request::{PickerKind, PickerRequestSpec};
use crate::picker_session::scan::{DirectoryScanOutcome, DirectoryScanResult};
use crate::picker_session::PickerLocation;
use crate::picker_session::SessionMessage;
use file_core::entry::{DirectoryEntry, EntryMetadata, FileKind};
use thumbnails::ThumbnailSourceMetadata;

fn image_session(files: &[&str]) -> PickerSession {
    let (reply, _receiver) = tokio::sync::oneshot::channel::<PickerResolution>();
    let base = tempfile::tempdir().unwrap();
    let mut session = PickerSession::new(
        &PickerRequestSpec {
            kind: PickerKind::OpenFile {
                multiple: false,
                directory: false,
            },
            accept_label: None,
            title: None,
            filters: Vec::new(),
            active_filter: None,
            start_folder: None,
            choices: Vec::new(),
        },
        "/req/thumb".to_string(),
        base.keep(),
        crate::picker_session::DisplayChoices::viewing(crate::picker_session::PickerViewMode::List),
        reply,
    );
    let entries = files
        .iter()
        .map(|&name| {
            DirectoryEntry::new(
                session.current_directory().unwrap().join(name),
                FileKind::File,
                EntryMetadata::default(),
                false,
            )
        })
        .collect();
    session.apply_scan(DirectoryScanResult {
        location: session.location().clone(),
        outcome: Ok(DirectoryScanOutcome {
            entries,
            ..Default::default()
        }),
    });
    session
}

/// 列表说它生成了这几行（Tondo 的列表照看得见的多生成几行）。
fn show_rows(session: &mut PickerSession, rows: std::ops::Range<usize>) {
    report_rows(session, rows, ScrollMotion::Resting);
}

fn report_rows(session: &mut PickerSession, rows: std::ops::Range<usize>, motion: ScrollMotion) {
    session.update(SessionMessage::EntriesShown {
        lane: None,
        shown: rows,
        motion,
    });
}

fn cached_png(request: &ThumbnailRequest) -> CachedThumbnail {
    CachedThumbnail {
        key: request.key(),
        source: request.source.clone(),
        output: PathBuf::from("/tmp/fake-thumbnail.png"),
        width: THUMBNAIL_MAX_EDGE,
        height: THUMBNAIL_MAX_EDGE,
        cache_hit: false,
        source_version: request.metadata,
    }
}

impl PickerSession {
    /// 出队的请求本身（不分行里的、预览的）。
    fn drained_requests(&mut self) -> Vec<ThumbnailRequest> {
        self.drain_pending_thumbnail_requests()
            .into_iter()
            .map(|due| due.request().clone())
            .collect()
    }
}

fn failure() -> ThumbnailLoadFailed {
    ThumbnailLoadFailed
}

fn queued_sources(session: &PickerSession) -> Vec<PathBuf> {
    session
        .thumbnails
        .queued
        .iter()
        .map(|request| request.source.clone())
        .collect()
}

#[test]
fn drain_limits_concurrency_to_four_and_pumps_on_completion() {
    let files: Vec<String> = (0..10).map(|index| format!("img{index}.png")).collect();
    let names: Vec<&str> = files.iter().map(String::as_str).collect();
    let mut session = image_session(&names);
    show_rows(&mut session, 0..10);

    session.schedule_visible_thumbnails();
    // 并发上限 4：一次 drain 最多给出 4 个请求。
    let drained = session.drained_requests();
    assert_eq!(drained.len(), 4);
    assert_eq!(session.thumbnails.in_flight.len(), 4);
    assert!(session.drained_requests().is_empty());

    // 就绪回信释放额度后，下一次 drain 自然补位（无需定时器）。
    let completed = drained[0].clone();
    session.accept_thumbnail_ready(completed.clone(), Ok(Some(cached_png(&completed))));
    assert_eq!(session.thumbnails.in_flight.len(), 3);
    assert_eq!(session.drained_requests().len(), 1);
    assert_eq!(session.thumbnails.in_flight.len(), 4);
}

/// 滚着：排着的行内请求清掉、先不做，扩展属性也不读，预览要的照做；停下后按眼前的那几项重新排。
#[test]
fn rows_wait_while_scrolling_and_restart_from_what_is_visible() {
    let files: Vec<String> = (0..40).map(|index| format!("img{index:02}.png")).collect();
    let names: Vec<&str> = files.iter().map(String::as_str).collect();
    let mut session = image_session(&names);
    report_rows(&mut session, 30..34, ScrollMotion::Moving);
    let preview = ThumbnailRequest::new(
        "/pictures/img00.png",
        thumbnails::ThumbnailSourceMetadata {
            len: 1,
            modified: None,
        },
        THUMBNAIL_MAX_EDGE,
    );
    assert!(session.enqueue_preview_thumbnail_request(preview.clone()));
    let drained = session.drained_requests();
    assert_eq!(
        drained
            .iter()
            .map(|request| &request.source)
            .collect::<Vec<_>>(),
        [&preview.source]
    );
    assert!(session.take_attribute_reads().is_empty());

    report_rows(&mut session, 34..38, ScrollMotion::Resting);
    let sources = queued_sources(&session);
    assert!(sources.iter().any(|source| source.ends_with("img34.png")));
    assert!(!sources.iter().any(|source| source.ends_with("img30.png")));
    assert!(!session.take_attribute_reads().is_empty());
}

#[test]
fn failure_backoff_blocks_rescheduling_until_expiry() {
    let mut session = image_session(&["broken.png"]);
    show_rows(&mut session, 0..10);

    session.schedule_visible_thumbnails();
    let request = session.drained_requests().pop().unwrap();
    session.accept_thumbnail_ready(request.clone(), Err(failure()));

    // backoff 期内不再对该图发请求。
    session.schedule_visible_thumbnails();
    assert!(session.drained_requests().is_empty());

    // 到期（人为回拨时间戳）后允许重试。
    let expired = Instant::now() - FAILURE_BACKOFF;
    session
        .thumbnails
        .failed_until
        .insert(request.key(), expired);
    session.schedule_visible_thumbnails();
    assert_eq!(session.drained_requests().len(), 1);
}

/// 预览档位只读缓存（解原图时顺带存那一档）；缓存里没有不算失败，下次照样去读。
#[test]
fn preview_requests_only_read_the_cache_and_a_miss_is_not_a_failure() {
    let mut session = image_session(&["photo.png"]);
    let request = ThumbnailRequest::new(
        session.rows()[0].entry.path(),
        ThumbnailSourceMetadata {
            len: 1,
            modified: None,
        },
        1024,
    );

    assert!(session.enqueue_preview_thumbnail_request(request.clone()));
    assert_eq!(
        session.drain_pending_thumbnail_requests(),
        [DueThumbnail::Preview(request.clone())]
    );
    session.accept_thumbnail_ready(request.clone(), Ok(None));

    assert!(session.thumbnail_ready(&request.source).is_none());
    assert!(session.enqueue_preview_thumbnail_request(request.clone()));
    assert_eq!(session.drained_requests(), [request]);
}

#[test]
fn late_reply_after_directory_change_is_discarded() {
    let mut session = image_session(&["old.png"]);
    show_rows(&mut session, 0..10);
    session.schedule_visible_thumbnails();
    let request = session.drained_requests().pop().unwrap();

    // 换目录清空在途/排队：旧目录的迟到回信必须整体丢弃。
    session.enter_location(PickerLocation::Directory(PathBuf::from("/other/directory")));
    session.accept_thumbnail_ready(request.clone(), Ok(Some(cached_png(&request))));
    assert!(session.thumbnail_ready(&request.source).is_none());
}

#[test]
fn ready_lru_is_capped_and_keeps_newest_entries() {
    let mut session = image_session(&["seed.png"]);
    let base = session.current_directory().unwrap().to_path_buf();
    let now = Instant::now();
    for index in 0..=READY_LIMIT {
        let source = base.join(format!("img{index}.png"));
        let request = ThumbnailRequest::new(
            &source,
            ThumbnailSourceMetadata {
                len: 0,
                modified: None,
            },
            THUMBNAIL_MAX_EDGE,
        );
        // 直接走状态层：先补一个在途占位再回信，模拟完整请求周期。
        session.thumbnails.in_flight.insert(request.key());
        session.thumbnails.accept_thumbnail_outcome(
            request.clone(),
            Ok(Some(cached_png(&request))),
            now,
        );
    }

    assert_eq!(session.thumbnails.ready.len(), READY_LIMIT);
    assert!(session.thumbnail_ready(&base.join("img0.png")).is_none());
    assert!(session
        .thumbnail_ready(&base.join(format!("img{READY_LIMIT}.png")))
        .is_some());
    assert_eq!(session.thumbnails.ready_order.len(), READY_LIMIT);
}

#[test]
fn only_rows_the_list_built_are_requested() {
    let files: Vec<String> = (0..100).map(|index| format!("img{index:03}.png")).collect();
    let names: Vec<&str> = files.iter().map(String::as_str).collect();
    let mut session = image_session(&names);
    let base = session.current_directory().unwrap().to_path_buf();

    // 列表还没说生成了哪几行：不发任何请求。
    session.schedule_visible_thumbnails();
    assert!(queued_sources(&session).is_empty());

    // 列表生成了第 32-57 行（看得见的 40-49 加上下多生成的）：只排这几行。
    show_rows(&mut session, 32..58);
    let sources = queued_sources(&session);
    assert_eq!(sources.len(), 26);
    assert_eq!(sources.first(), Some(&base.join("img032.png")));
    assert_eq!(sources.last(), Some(&base.join("img057.png")));
    // 列表模式请求 96 档（与主程序列表同档；大图档的断言在 view_mode 测试）。
    assert!(session
        .thumbnails
        .queued
        .iter()
        .all(|request| request.max_edge == THUMBNAIL_MAX_EDGE));
}

#[test]
fn non_image_rows_and_cache_dir_sources_are_not_enqueued() {
    let mut session = image_session(&[]);
    session.apply_scan(DirectoryScanResult {
        location: session.location().clone(),
        outcome: Ok(DirectoryScanOutcome {
            entries: vec![
                DirectoryEntry::new(
                    session.current_directory().unwrap().join("photo.jpg"),
                    FileKind::File,
                    EntryMetadata::default(),
                    false,
                ),
                DirectoryEntry::new(
                    session.current_directory().unwrap().join("notes.txt"),
                    FileKind::File,
                    EntryMetadata::default(),
                    false,
                ),
                DirectoryEntry::new(
                    session.current_directory().unwrap().join("subdir"),
                    FileKind::Directory,
                    EntryMetadata::default(),
                    false,
                ),
            ],
            ..Default::default()
        }),
    });
    // 把缓存目录指到当前目录：其中的"图片"必须被拒（spec 合同），
    // 非图片与目录行同样不入队。
    session.thumbnails.cache_dir = session.current_directory().unwrap().to_path_buf();
    show_rows(&mut session, 0..10);

    session.schedule_visible_thumbnails();
    assert!(queued_sources(&session).is_empty());
}

#[test]
fn icon_view_upgrades_small_ready_thumbnail_and_late_small_reply_never_downgrades() {
    let mut session = image_session(&["photo.png"]);
    let source = session.current_directory().unwrap().join("photo.png");
    show_rows(&mut session, 0..10);

    // 列表档就绪后切大图：就绪档位不足，必须补请求大档。
    session.schedule_visible_thumbnails();
    let small = session.drained_requests().pop().unwrap();
    assert_eq!(small.max_edge, THUMBNAIL_MAX_EDGE);
    session.accept_thumbnail_ready(small.clone(), Ok(Some(cached_png(&small))));
    session.update(SessionMessage::ViewModeSelected {
        mode: crate::picker_session::PickerViewMode::Icons,
    });
    session.schedule_visible_thumbnails();
    let large = session.drained_requests().pop().unwrap();
    assert_eq!(large.max_edge, 192);
    session.accept_thumbnail_ready(large.clone(), Ok(Some(cached_png(&large))));
    let ready = &session.thumbnails.ready[&source];
    assert_eq!(ready.edge, 192);
    // 大的还没解成像素时接着画小的。
    assert_eq!(ready.smaller, Some(cached_png(&small)));

    // 切回列表：大档覆盖小档需求，不再请求。
    session.update(SessionMessage::ViewModeSelected {
        mode: crate::picker_session::PickerViewMode::List,
    });
    session.schedule_visible_thumbnails();
    assert!(session.drained_requests().is_empty());

    // 迟到的小档回信不降档。
    session.thumbnails.in_flight.insert(small.key());
    session.accept_thumbnail_ready(small.clone(), Ok(Some(cached_png(&small))));
    assert_eq!(session.thumbnails.ready[&source].edge, 192);
}

/// Tondo 版不报滚动位置，列表说生成了哪几项：只给这几项排缩略图。
#[test]
fn rows_the_list_says_it_shows_get_thumbnails_without_a_scroll_position() {
    let names: Vec<String> = (0..40).map(|index| format!("img{index:02}.png")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut session = image_session(&names);
    assert!(
        session.drain_pending_thumbnail_requests().is_empty(),
        "还没说生成了哪几项"
    );
    session.update(SessionMessage::EntriesShown {
        lane: None,
        shown: 30..45,
        motion: ScrollMotion::Resting,
    });
    let due: Vec<String> = session
        .drain_pending_thumbnail_requests()
        .iter()
        .map(|due| {
            due.request()
                .source
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(
        due,
        ["img30.png", "img31.png", "img32.png", "img33.png"],
        "并发上限内，从第 30 项起"
    );
}
