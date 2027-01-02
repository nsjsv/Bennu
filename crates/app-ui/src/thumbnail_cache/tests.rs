use super::*;
use file_core::DirectoryEntry;

#[test]
fn cache_only_work_dispatches_with_its_policy_intact() {
    let mut cache = ThumbnailCache::new(PathBuf::from("cache"));
    let request = thumbnail_request("photo.png", 1);

    let waits = cache.enqueue_cached_request(
        request.clone(),
        ThumbnailPurpose::Preview,
        ThumbnailPriority::Preview,
    );
    assert!(waits);

    // 派发链路不得改写 CacheOnly:该策略保证只读磁盘缓存,零解码。
    let batch = cache.take_next_batch();
    assert_eq!(batch.len(), 1);
    assert_eq!(batch[0].load_policy, ThumbnailLoadPolicy::CacheOnly);
    assert_eq!(batch[0].request, request);
}

fn thumbnail_request(file_name: &str, len: u64) -> ThumbnailRequest {
    ThumbnailRequest::new(
        PathBuf::from(file_name),
        ThumbnailSourceMetadata {
            len,
            modified: None,
        },
        LIST_THUMBNAIL_EDGE,
    )
}

#[test]
fn preview_work_uses_extra_slot_when_list_work_fills_normal_slots() {
    let mut cache = ThumbnailCache::new(PathBuf::from("cache"));
    for index in 0..max_in_flight() {
        cache.enqueue_request(
            thumbnail_request(&format!("list-{index}.png"), index as u64),
            ThumbnailPurpose::List,
            ThumbnailPriority::Focused,
        );
    }

    let first_batch = cache.take_next_batch();

    assert_eq!(first_batch.len(), max_in_flight());
    assert!(first_batch
        .iter()
        .all(|work| work.purpose == ThumbnailPurpose::List));

    let preview_request = thumbnail_request("preview.png", 3);
    cache.enqueue_request(
        preview_request.clone(),
        ThumbnailPurpose::Preview,
        ThumbnailPriority::Preview,
    );

    let preview_batch = cache.take_next_batch();

    assert_eq!(preview_batch.len(), PREVIEW_IN_FLIGHT_EXTRA);
    assert_eq!(preview_batch[0].purpose, ThumbnailPurpose::Preview);
    assert_eq!(preview_batch[0].request, preview_request);
}

#[test]
fn preview_extra_slot_allows_only_one_preview_work() {
    let mut cache = ThumbnailCache::new(PathBuf::from("cache"));
    for index in 0..max_in_flight() {
        cache.enqueue_request(
            thumbnail_request(&format!("list-{index}.png"), index as u64),
            ThumbnailPurpose::List,
            ThumbnailPriority::Focused,
        );
    }
    assert_eq!(cache.take_next_batch().len(), max_in_flight());

    cache.enqueue_request(
        thumbnail_request("preview-a.png", 3),
        ThumbnailPurpose::Preview,
        ThumbnailPriority::Preview,
    );
    assert_eq!(cache.take_next_batch().len(), PREVIEW_IN_FLIGHT_EXTRA);

    cache.enqueue_request(
        thumbnail_request("preview-b.png", 4),
        ThumbnailPurpose::Preview,
        ThumbnailPriority::Preview,
    );

    assert!(cache.take_next_batch().is_empty());
}

#[test]
fn pruning_scope_removes_only_stale_queued_work() {
    let mut cache = ThumbnailCache::new(PathBuf::from("cache"));
    let scope = ThumbnailScope::PaneLocation {
        pane_id: 1,
        location: LocationKey::Directory(PathBuf::from("/workspace")),
    };
    let kept_request = thumbnail_request("kept.png", 1);
    let stale_request = thumbnail_request("stale.png", 2);
    let preview_request = thumbnail_request("preview.png", 3);

    cache.enqueue_request_for_scope(
        kept_request.clone(),
        ThumbnailPurpose::List,
        ThumbnailPriority::Visible,
        scope.clone(),
    );
    cache.enqueue_request_for_scope(
        stale_request,
        ThumbnailPurpose::List,
        ThumbnailPriority::Visible,
        scope.clone(),
    );
    cache.enqueue_request(
        preview_request.clone(),
        ThumbnailPurpose::Preview,
        ThumbnailPriority::Preview,
    );

    cache.prune_scope_except(&scope, &[kept_request.key()]);

    let batch = cache.take_next_batch();
    let sources = batch
        .into_iter()
        .map(|work| work.request.source)
        .collect::<Vec<_>>();
    assert!(sources.contains(&kept_request.source));
    assert!(sources.contains(&preview_request.source));
    assert!(!sources.contains(&PathBuf::from("stale.png")));
}

/// 滚动中的位置排着的缩略图不开始做（别的位置、预览照常），停下后从可见的做起；悬停提级的
/// 不带位置，也跟着原来的位置一起暂停。
#[test]
fn work_of_a_scrolling_location_waits_until_it_rests() {
    let mut cache = ThumbnailCache::new(PathBuf::from("cache"));
    let scrolling = ThumbnailScope::PaneLocation {
        pane_id: 1,
        location: LocationKey::Directory(PathBuf::from("/workspace")),
    };
    let other = ThumbnailScope::PaneLocation {
        pane_id: 2,
        location: LocationKey::Directory(PathBuf::from("/elsewhere")),
    };
    let flying_past = thumbnail_request("flying-past.png", 1);
    let hovered = thumbnail_request("hovered.png", 2);
    let elsewhere = thumbnail_request("elsewhere.png", 3);
    let preview = thumbnail_request("preview.png", 4);
    for request in [&flying_past, &hovered] {
        cache.enqueue_request_for_scope(
            request.clone(),
            ThumbnailPurpose::List,
            ThumbnailPriority::Visible,
            scrolling.clone(),
        );
    }
    cache.enqueue_request(
        hovered.clone(),
        ThumbnailPurpose::List,
        ThumbnailPriority::Focused,
    );
    cache.enqueue_request_for_scope(
        elsewhere.clone(),
        ThumbnailPurpose::List,
        ThumbnailPriority::Visible,
        other,
    );
    cache.enqueue_request(
        preview.clone(),
        ThumbnailPurpose::Preview,
        ThumbnailPriority::Preview,
    );

    cache.note_scroll_motion(scrolling.clone(), ScrollMotion::Moving);
    let batch = cache.take_next_batch();
    let started = batch
        .iter()
        .map(|work| work.request.source.clone())
        .collect::<Vec<_>>();
    assert_eq!(started.len(), 2);
    assert!(started.contains(&elsewhere.source));
    assert!(started.contains(&preview.source));
    // 双核机器上同时只解两张：先解完的腾出名额，停下的位置才轮得上。
    for work in &batch {
        cache.finish(&work.key());
    }

    cache.note_scroll_motion(scrolling, ScrollMotion::Resting);
    let started = cache
        .take_next_batch()
        .into_iter()
        .map(|work| work.request.source)
        .collect::<Vec<_>>();
    assert_eq!(started, [hovered.source, flying_past.source]);
}

/// 换了看法要的是另一档：同一版做好的各档都拿得出来先画着；文件换了内容，旧版的一张也不拿。
#[test]
fn every_ready_size_of_the_current_version_is_at_hand() {
    let photo = |len| {
        DirectoryEntry::new(
            PathBuf::from("/w/photo.png"),
            file_core::FileKind::File,
            file_core::EntryMetadata {
                len,
                ..Default::default()
            },
            false,
        )
    };
    let mut cache = ThumbnailCache::new(PathBuf::from("/cache"));
    for edge in [48, LIST_THUMBNAIL_EDGE * 4] {
        let request = ThumbnailRequest::for_entry(&photo(1), edge).unwrap();
        cache.insert_ready(
            CachedThumbnail {
                key: request.key(),
                source: request.source.clone(),
                output: PathBuf::from("/cache/photo.png"),
                width: edge,
                height: edge,
                cache_hit: false,
                source_version: request.metadata,
            },
            edge,
        );
    }

    let sizes = |version| {
        let request = ThumbnailRequest::for_entry(&photo(version), 48).unwrap();
        cache.ready_sizes_for_request(&request).count()
    };
    assert_eq!((sizes(1), sizes(2)), (2, 0));
}

#[test]
fn queue_rejects_sources_inside_thumbnail_cache_dir() {
    let mut cache = ThumbnailCache::new(PathBuf::from("/cache/thumbnails"));
    cache.enqueue_request(
        thumbnail_request("/cache/thumbnails/generated.png", 1),
        ThumbnailPurpose::List,
        ThumbnailPriority::Visible,
    );
    cache.enqueue_request(
        thumbnail_request("/cache/thumbnails/nested/generated.png", 2),
        ThumbnailPurpose::List,
        ThumbnailPriority::Visible,
    );
    let sibling_request = thumbnail_request("/cache/thumbnails-extra/photo.png", 3);
    cache.enqueue_request(
        sibling_request.clone(),
        ThumbnailPurpose::List,
        ThumbnailPriority::Visible,
    );

    let batch = cache.take_next_batch();

    assert_eq!(batch.len(), 1);
    assert_eq!(batch[0].request, sibling_request);
}

#[test]
fn ready_cache_trims_oldest_entries() {
    let mut cache = ThumbnailCache::new(PathBuf::from("cache"));
    let first_request = thumbnail_request("image-0.png", 0);
    let second_request = thumbnail_request("image-1.png", 1);
    let newest_request = thumbnail_request("image-newest.png", 9999);

    for index in 0..MAX_READY_THUMBNAILS {
        let request = thumbnail_request(&format!("image-{index}.png"), index as u64);
        cache.insert_ready(cached_thumbnail_for_request(&request), LIST_THUMBNAIL_EDGE);
    }
    cache.insert_ready(
        cached_thumbnail_for_request(&newest_request),
        LIST_THUMBNAIL_EDGE,
    );

    assert_eq!(cache.ready.len(), MAX_READY_THUMBNAILS);
    assert!(cache.ready_for_request(&first_request).is_none());
    assert!(cache.ready_for_request(&second_request).is_some());
    assert!(cache.ready_for_request(&newest_request).is_some());
}

/// 每个源文件只留一版：读到新一版时旧版各档（含大小、修改时间还没补上时的键）都拿不出来，
/// 同一版换个键来要照常留着。
#[test]
fn a_new_version_of_a_source_replaces_every_size_of_the_old_one() {
    let mut cache = ThumbnailCache::new(PathBuf::from("cache"));
    let source = PathBuf::from("photo.png");
    let old_version = ThumbnailSourceMetadata {
        len: 1,
        modified: Some(std::time::UNIX_EPOCH + Duration::from_secs(1)),
    };
    let unknown = ThumbnailSourceMetadata {
        len: 0,
        modified: None,
    };
    let new_version = ThumbnailSourceMetadata {
        len: 2,
        modified: Some(std::time::UNIX_EPOCH + Duration::from_secs(2)),
    };
    let pending = ThumbnailRequest::new(&source, unknown, LIST_THUMBNAIL_EDGE);
    let old_list = ThumbnailRequest::new(&source, old_version, LIST_THUMBNAIL_EDGE);
    let old_preview = ThumbnailRequest::new(&source, old_version, PREVIEW_THUMBNAIL_MAX_EDGE);
    for request in [&pending, &old_list, &old_preview] {
        cache.insert_ready(thumbnail_depicting(request, old_version), request.max_edge);
    }
    assert!(cache.ready_for_request(&pending).is_some());
    assert_eq!(
        cache.largest_ready_for_source(&source).unwrap().max_edge,
        PREVIEW_THUMBNAIL_MAX_EDGE
    );

    let new_list = ThumbnailRequest::new(&source, new_version, LIST_THUMBNAIL_EDGE);
    cache.insert_ready(
        thumbnail_depicting(&new_list, new_version),
        LIST_THUMBNAIL_EDGE,
    );

    for stale in [&pending, &old_list, &old_preview] {
        assert!(cache.ready_for_request(stale).is_none());
    }
    assert_eq!(
        cache.largest_ready_for_source(&source).unwrap().max_edge,
        LIST_THUMBNAIL_EDGE
    );
    assert_eq!(cache.ready.len(), 1);
    assert_eq!(cache.ready_order.len(), 1);
}

#[test]
fn forgetting_a_source_drops_all_its_sizes_only() {
    let mut cache = ThumbnailCache::new(PathBuf::from("cache"));
    let changed = thumbnail_request("changed.png", 1);
    let changed_preview = ThumbnailRequest::new(
        &changed.source,
        changed.metadata,
        PREVIEW_THUMBNAIL_MAX_EDGE,
    );
    let untouched = thumbnail_request("untouched.png", 2);
    for request in [&changed, &changed_preview, &untouched] {
        cache.insert_ready(cached_thumbnail_for_request(request), request.max_edge);
    }

    cache.forget_source(&changed.source);

    assert!(cache.largest_ready_for_source(&changed.source).is_none());
    assert!(cache.ready_for_request(&changed_preview).is_none());
    assert!(cache.ready_for_request(&untouched).is_some());
    assert_eq!(cache.ready_order.len(), 1);
}

#[test]
fn failure_entries_expire_after_backoff_window() {
    let mut cache = ThumbnailCache::new(PathBuf::from("cache"));
    let key = thumbnail_request("broken.png", 1).key();
    cache.mark_failure(key.clone(), ThumbnailLoadPolicy::LoadOrGenerate);

    // 退避期内保留；退避期过后必须被清扫，失败表不允许无限累积。
    cache.sweep_expired_failures(Instant::now());
    assert!(cache.failures.contains_key(&key));

    cache.sweep_expired_failures(Instant::now() + FAILURE_BACKOFF);
    assert!(!cache.failures.contains_key(&key));
    assert!(cache.failure_order.is_empty());
}

fn thumbnail_depicting(
    request: &ThumbnailRequest,
    version: ThumbnailSourceMetadata,
) -> CachedThumbnail {
    CachedThumbnail {
        source_version: version,
        ..cached_thumbnail_for_request(request)
    }
}

fn cached_thumbnail_for_request(request: &ThumbnailRequest) -> CachedThumbnail {
    CachedThumbnail {
        key: request.key(),
        source: request.source.clone(),
        output: PathBuf::from(format!("{}.thumb.png", request.key().as_str())),
        width: LIST_THUMBNAIL_EDGE,
        height: LIST_THUMBNAIL_EDGE,
        cache_hit: true,
        source_version: request.metadata,
    }
}
