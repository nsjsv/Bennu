use std::path::{Path, PathBuf};

use file_core::{DirectoryEntry, EntryMetadata, FileKind};

use bennu_ui_types::mouse;
use bennu_ui_types::Point;

use crate::app::FileBrowser;
use crate::config::ui_thread_startup_config;
use crate::model::{
    ImagePreviewContent, ImageViewports, Message, PreviewContent, PreviewImageViewportMessage,
    PreviewMessage, PreviewState,
};
use bennu_preview::engine::PreviewLoadSurface;
use bennu_preview::image_preview_viewport::ImagePreviewViewport;
use bennu_preview::original_image_preview::ImageProbeError;

fn browser_with_image(path: &Path) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(ui_thread_startup_config());
    let mut metadata = EntryMetadata::default();
    metadata.len = 1;
    browser.tab_mut().entries = vec![DirectoryEntry::new(
        path.to_path_buf(),
        FileKind::File,
        metadata,
        false,
    )]
    .into();
    browser
}

/// 把正在等的大小关按量到 `size` 字节收尾：路径、类型、上限都是宿主自己会给的。
pub(super) fn size_measured(browser: &FileBrowser, size: u64) -> Message {
    let Some(PreviewState::Loading(path)) = &browser.preview_engine.preview else {
        panic!("no size check is waiting");
    };
    let classification = bennu_preview::preview_loading::classify_preview_path(
        path,
        &browser.user_config.preview_extension_rules,
    )
    .expect("a size check runs only for classified files");
    Message::Preview(PreviewMessage::FileSizeMeasured(
        bennu_preview::engine::FileSizeMeasured {
            generation: browser.preview_engine.size_check_generation,
            path: path.clone(),
            classification,
            limit: classification.size_limit(browser.user_config.preview_size_limits),
            size: Some(size),
        },
    ))
}

fn raster_result() -> bennu_preview::original_image_preview::OriginalImagePreview {
    bennu_preview::original_image_preview::OriginalImagePreview::Raster {
        raster_handle: bennu_preview::picture::Picture::from_rgba(4, 3, vec![0; 48]),
        placeholder_handle: bennu_preview::picture::Picture::from_rgba(1, 1, vec![0, 0, 0, 255]),
        width: 4,
        height: 3,
        pixel_width: 4,
        has_alpha: false,
    }
}

fn thumbnail_content(path: PathBuf, handle: bennu_preview::picture::Picture) -> PreviewContent {
    PreviewContent::Image(ImagePreviewContent::Thumbnail {
        path,
        handle,
        width: 1,
        height: 1,
        max_edge: 512,
    })
}

#[test]
fn original_result_replaces_loading_preview_with_raster_content() {
    let path = PathBuf::from("/workspace/photo.png");
    let mut browser = browser_with_image(&path);
    browser.preview_engine.preview = Some(PreviewState::Loading(path.clone()));
    let generation = browser
        .preview_engine
        .next_original_image_preview_generation();

    let command =
        browser.accept_original_image_preview(path.clone(), generation, Ok(raster_result()));

    assert!(matches!(
        &browser.preview_engine.preview,
        Some(PreviewState::Ready(PreviewContent::Image(
            ImagePreviewContent::OriginalRaster {
                width: 4,
                height: 3,
                ..
            }
        )))
    ));
    assert!(browser.preview_engine.preview_window.is_some());
    assert!(command.units() > 0);
}

#[test]
fn original_result_replaces_thumbnail_placeholder() {
    let path = PathBuf::from("/workspace/photo.png");
    let mut browser = browser_with_image(&path);
    let thumbnail_handle = bennu_preview::picture::Picture::from_rgba(1, 1, vec![1, 2, 3, 255]);
    let thumbnail = thumbnail_handle.clone();
    browser.preview_engine.preview = Some(PreviewState::Ready(thumbnail_content(
        path.clone(),
        thumbnail_handle,
    )));
    let preview_window = bennu_ui_types::window::Id::unique();
    browser.preview_engine.preview_window = Some(preview_window);
    let generation = browser
        .preview_engine
        .next_original_image_preview_generation();

    let command =
        browser.accept_original_image_preview(path.clone(), generation, Ok(raster_result()));

    assert!(matches!(
        &browser.preview_engine.preview,
        Some(PreviewState::Ready(PreviewContent::Image(
            ImagePreviewContent::OriginalRaster {
                placeholder_handle,
                ..
            }
        ))) if *placeholder_handle == thumbnail
    ));
    assert_eq!(browser.preview_engine.preview_window, Some(preview_window));
    // 窗口已开，不再开窗；只有把键盘交给图片（缩放键）的那一下。
    assert_eq!(command.units(), 1);
}

#[test]
fn stale_original_result_is_rejected_after_preview_clear() {
    let path = PathBuf::from("/workspace/photo.png");
    let mut browser = browser_with_image(&path);
    browser.preview_engine.preview = Some(PreviewState::Loading(path.clone()));
    let stale_generation = browser
        .preview_engine
        .next_original_image_preview_generation();
    browser.preview_engine.clear_preview();
    browser.preview_engine.preview = Some(PreviewState::Loading(path.clone()));

    drop(browser.accept_original_image_preview(path, stale_generation, Ok(raster_result())));

    assert!(matches!(
        browser.preview_engine.preview,
        Some(PreviewState::Loading(_))
    ));
}

#[test]
fn original_failure_preserves_path_for_retry() {
    let path = PathBuf::from("/workspace/photo.png");
    let mut browser = browser_with_image(&path);
    browser.preview_engine.preview = Some(PreviewState::Loading(path.clone()));
    let generation = browser
        .preview_engine
        .next_original_image_preview_generation();

    let command = browser.accept_original_image_preview(
        path.clone(),
        generation,
        Err("could not decode original image".to_owned()),
    );

    assert!(matches!(
        &browser.preview_engine.preview,
        Some(PreviewState::ImageError {
            path: current,
            error: message,
        }) if current == &path && message.contains("decode")
    ));
    assert!(browser.preview_engine.preview_window.is_some());
    assert!(command.units() > 0);

    drop(browser.retry_image_preview(path.clone()));
    assert!(matches!(
        &browser.preview_engine.preview,
        Some(PreviewState::Loading(current)) if current == &path
    ));
}

/// 连尺寸都读不出来的图：窗口照样打开，里面说为什么、能重试，不另外弹一条。
#[test]
fn a_photo_that_cannot_be_measured_says_why_in_its_own_window() {
    let path = PathBuf::from("/workspace/photo.png");
    let mut browser = browser_with_image(&path);
    browser.preview_engine.preview = Some(PreviewState::Loading(path.clone()));
    let generation = browser
        .preview_engine
        .next_original_image_preview_generation();

    drop(browser.accept_image_preview_dimensions(
        path.clone(),
        generation,
        Err(ImageProbeError::Failed("it is damaged".to_owned())),
    ));

    assert!(matches!(
        &browser.preview_engine.preview,
        Some(PreviewState::ImageError { path: current, error })
            if current == &path && error == "it is damaged"
    ));
    assert!(browser.preview_engine.preview_window.is_some());
    assert!(browser.global_error_notification.is_none());
}

#[test]
fn original_result_cannot_replace_existing_original_content() {
    let path = PathBuf::from("/workspace/photo.png");
    let mut browser = browser_with_image(&path);
    browser.preview_engine.preview = Some(PreviewState::Ready(PreviewContent::Image(
        ImagePreviewContent::OriginalRaster {
            path: path.clone(),
            raster_handle: bennu_preview::picture::Picture::from_rgba(2, 2, vec![255; 16]),
            placeholder_handle: bennu_preview::picture::Picture::from_rgba(
                1,
                1,
                vec![0, 0, 0, 255],
            ),
            width: 2,
            height: 2,
            pixel_width: 2,
            has_alpha: false,
        },
    )));
    let generation = browser
        .preview_engine
        .next_original_image_preview_generation();

    drop(browser.accept_original_image_preview(path, generation, Ok(raster_result())));

    assert!(matches!(
        browser.preview_engine.preview,
        Some(PreviewState::Ready(PreviewContent::Image(
            ImagePreviewContent::OriginalRaster {
                width: 2,
                height: 2,
                ..
            }
        )))
    ));
}

#[test]
fn clear_preview_drops_original_image_state() {
    let path = PathBuf::from("/workspace/photo.png");
    let mut browser = browser_with_image(&path);
    browser.preview_engine.preview = Some(PreviewState::Ready(PreviewContent::Image(
        ImagePreviewContent::OriginalRaster {
            path: path.clone(),
            raster_handle: bennu_preview::picture::Picture::from_rgba(16, 16, vec![7; 1024]),
            placeholder_handle: bennu_preview::picture::Picture::from_rgba(
                1,
                1,
                vec![0, 0, 0, 255],
            ),
            width: 16,
            height: 16,
            pixel_width: 16,
            has_alpha: false,
        },
    )));

    browser.preview_engine.clear_preview();

    assert!(browser.preview_engine.preview.is_none());
}

#[test]
fn clear_preview_drops_pending_original_image_request() {
    let path = PathBuf::from("/workspace/photo.png");
    let mut browser = browser_with_image(&path);
    browser.preview_engine.preview = Some(PreviewState::Loading(path.clone()));
    let generation = browser
        .preview_engine
        .next_original_image_preview_generation();
    drop(browser.accept_image_preview_dimensions(
        path,
        generation,
        Ok(bennu_preview::original_image_preview::ImageProbe {
            width: 320,
            height: 240,
            animated: false,
        }),
    ));
    assert!(browser
        .preview_engine
        .pending_preview_thumbnail_display
        .is_some());
    let cancellation = browser
        .preview_engine
        .original_image_preview_cancel
        .clone()
        .expect("pending original image request cancellation");

    browser.preview_engine.clear_preview();

    assert!(browser
        .preview_engine
        .pending_preview_thumbnail_display
        .is_none());
    assert!(cancellation.is_cancelled());
    assert!(browser
        .preview_engine
        .original_image_preview_cancel
        .is_none());
}

#[test]
fn new_original_request_drops_previous_pending_request() {
    let path = PathBuf::from("/workspace/photo.png");
    let mut browser = browser_with_image(&path);
    browser.preview_engine.preview = Some(PreviewState::Loading(path.clone()));
    let generation = browser
        .preview_engine
        .next_original_image_preview_generation();
    drop(browser.accept_image_preview_dimensions(
        path,
        generation,
        Ok(bennu_preview::original_image_preview::ImageProbe {
            width: 320,
            height: 240,
            animated: false,
        }),
    ));
    assert!(browser
        .preview_engine
        .pending_preview_thumbnail_display
        .is_some());
    let previous_cancellation = browser
        .preview_engine
        .original_image_preview_cancel
        .clone()
        .expect("pending original image request cancellation");

    browser
        .preview_engine
        .next_original_image_preview_generation();

    assert!(browser
        .preview_engine
        .pending_preview_thumbnail_display
        .is_none());
    assert!(previous_cancellation.is_cancelled());
    assert!(browser
        .preview_engine
        .original_image_preview_cancel
        .as_ref()
        .is_some_and(|cancellation| !cancellation.is_cancelled()));
}

fn directory_entry_at(path: &Path) -> DirectoryEntry {
    let mut metadata = EntryMetadata::default();
    metadata.len = 1;
    DirectoryEntry::new(path.to_path_buf(), FileKind::Directory, metadata, false)
}

fn file_entry_at(path: &Path) -> DirectoryEntry {
    let mut metadata = EntryMetadata::default();
    metadata.len = 1;
    DirectoryEntry::new(path.to_path_buf(), FileKind::File, metadata, false)
}

fn directory_preview_content(root: &Path, names: &[(&str, FileKind)]) -> PreviewContent {
    let listing = names
        .iter()
        .map(|(name, kind)| {
            let path = root.join(name);
            match kind {
                FileKind::Directory => directory_entry_at(&path),
                _ => file_entry_at(&path),
            }
        })
        .collect();
    PreviewContent::Folder(Box::new(bennu_preview::folder_preview::FolderPreview::new(
        root.to_path_buf(),
        listing,
        file_core::ScanOptions::default(),
    )))
}

fn ready_folder(browser: &FileBrowser) -> &bennu_preview::folder_preview::FolderPreview {
    match &browser.preview_engine.preview {
        Some(PreviewState::Ready(PreviewContent::Folder(folder))) => folder,
        _ => panic!("folder preview expected"),
    }
}

fn is_expanded(node: &bennu_preview::folder_preview::FolderNode) -> bool {
    node.folder.as_ref().is_some_and(|state| state.expanded)
}

fn children(
    node: &bennu_preview::folder_preview::FolderNode,
) -> &[bennu_preview::folder_preview::FolderNode] {
    match &node.folder.as_ref().expect("folder").listing {
        bennu_preview::folder_preview::FolderListing::Loaded(children) => children,
        _ => panic!("listed folder expected"),
    }
}

fn folder_listed(browser: &mut FileBrowser, directory: PathBuf, listing: Vec<DirectoryEntry>) {
    let generation = browser.preview_engine.folder_preview_generation;
    drop(
        browser.update(Message::Preview(PreviewMessage::FolderPreview(
            bennu_preview::folder_preview::FolderPreviewMessage::Listed {
                generation,
                directory,
                outcome: Ok(listing),
            },
        ))),
    );
}

#[test]
fn directory_preview_auto_expands_root_directories_by_default() {
    let root = PathBuf::from("/workspace");
    let (mut browser, _) = FileBrowser::new(ui_thread_startup_config());
    browser.preview_engine.preview = Some(PreviewState::Loading(root.clone()));

    let command = browser.accept_preview(
        root.clone(),
        Ok(directory_preview_content(
            &root,
            &[("src", FileKind::Directory), ("README.md", FileKind::File)],
        )),
    );

    let entries = ready_folder(&browser).entries();
    assert!(is_expanded(&entries[0]));
    assert!(!is_expanded(&entries[1]));
    assert!(command.units() > 0);
}

#[test]
fn directory_preview_without_auto_expansion_stays_collapsed() {
    let root = PathBuf::from("/workspace");
    let (mut browser, _) = FileBrowser::new(ui_thread_startup_config());
    browser.user_config.preview_directory_expand_levels = 0;
    browser.preview_engine.preview = Some(PreviewState::Loading(root.clone()));

    drop(browser.accept_preview(
        root.clone(),
        Ok(directory_preview_content(
            &root,
            &[("src", FileKind::Directory)],
        )),
    ));

    assert!(!is_expanded(&ready_folder(&browser).entries()[0]));
}

/// 展开层数在打开时定下：这次会话里往下读到的文件夹都按它展开，之后改设置不影响。
#[test]
fn directory_preview_children_expand_up_to_configured_levels() {
    let root = PathBuf::from("/workspace");
    let src_dir = root.join("src");
    let (mut browser, _) = FileBrowser::new(ui_thread_startup_config());
    browser.user_config.preview_directory_expand_levels = 2;
    browser.preview_engine.preview = Some(PreviewState::Loading(root.clone()));
    drop(browser.accept_preview(
        root.clone(),
        Ok(directory_preview_content(
            &root,
            &[("src", FileKind::Directory)],
        )),
    ));

    folder_listed(
        &mut browser,
        src_dir.clone(),
        vec![
            directory_entry_at(&src_dir.join("app")),
            file_entry_at(&src_dir.join("main.rs")),
        ],
    );
    let src = &ready_folder(&browser).entries()[0];
    assert!(is_expanded(&children(src)[0]));

    browser.user_config.preview_directory_expand_levels = 1;
    folder_listed(
        &mut browser,
        src_dir.join("app"),
        vec![directory_entry_at(&src_dir.join("app").join("deep"))],
    );
    let src = &ready_folder(&browser).entries()[0];
    let deep = &children(&children(src)[0])[0];
    assert_eq!(deep.name, "deep");
    assert!(!is_expanded(deep));
}

#[test]
fn opening_a_new_preview_session_resets_the_image_viewport() {
    let path = PathBuf::from("/workspace/photo.png");
    let mut browser = browser_with_image(&path);
    let viewports = &mut browser.preview_engine.image_viewports;
    viewports.window.scale = 4.0;
    viewports.window.offset = Point::new(40.0, -20.0);
    viewports.panel.scale = 2.0;

    drop(browser.open_preview_for_resolved_path(path.clone(), FileKind::File));

    assert_eq!(
        browser.preview_engine.image_viewports,
        ImageViewports::default()
    );
}

#[test]
fn image_viewport_messages_are_ignored_without_a_ready_image_preview() {
    let path = PathBuf::from("/workspace/photo.png");
    let mut browser = browser_with_image(&path);
    browser.preview_engine.preview = Some(PreviewState::Loading(path));
    browser.preview_engine.image_viewports.window.panning = true;

    drop(
        browser.update(Message::Preview(PreviewMessage::PreviewImageViewport(
            PreviewLoadSurface::StandaloneWindow,
            PreviewImageViewportMessage::Zoomed(
                mouse::ScrollDelta::Lines { x: 0.0, y: 3.0 },
                Point::new(300.0, 200.0),
            ),
        ))),
    );

    assert_eq!(browser.preview_engine.image_viewports.window.scale, 1.0);
}

#[test]
fn zoom_and_reset_update_the_viewport_for_ready_image_previews() {
    let path = PathBuf::from("/workspace/photo.png");
    let mut browser = browser_with_image(&path);
    browser.preview_engine.preview = Some(PreviewState::Ready(thumbnail_content(
        path,
        bennu_preview::picture::Picture::from_rgba(1, 1, vec![0, 0, 0, 255]),
    )));

    drop(
        browser.update(Message::Preview(PreviewMessage::PreviewImageViewport(
            PreviewLoadSurface::StandaloneWindow,
            PreviewImageViewportMessage::Zoomed(
                mouse::ScrollDelta::Lines { x: 0.0, y: 1.0 },
                Point::new(300.0, 200.0),
            ),
        ))),
    );

    assert!(browser.preview_engine.image_viewports.window.scale > 1.0);
    assert!(browser.preview_engine.image_viewports.window.is_zoomed());

    drop(
        browser.update(Message::Preview(PreviewMessage::PreviewImageViewport(
            PreviewLoadSurface::StandaloneWindow,
            PreviewImageViewportMessage::FitRequested,
        ))),
    );
    assert_eq!(
        browser.preview_engine.image_viewports.window,
        ImagePreviewViewport::default()
    );
}

/// 空格窗口拿着会话、侧边也显示着同一张时，在侧边拖图按侧边自己的大小钳制，窗口不动。
#[test]
fn the_side_panel_pans_within_its_own_size_while_the_window_holds_the_session() {
    let path = PathBuf::from("/workspace/photo.png");
    let mut browser = browser_with_image(&path);
    browser.preview_engine.preview_window = Some(bennu_ui_types::window::Id::unique());
    browser.preview_engine.preview_load_surface = PreviewLoadSurface::StandaloneWindow;
    browser.preview_engine.preview_size = bennu_preview::preview::PreviewSize {
        width: 1600.0,
        height: 1200.0,
    };
    browser.preview_engine.preview = Some(PreviewState::Ready(thumbnail_content(
        path,
        bennu_preview::picture::Picture::from_rgba(1, 1, vec![0, 0, 0, 255]),
    )));
    let panel = |message| {
        Message::Preview(PreviewMessage::PreviewImageViewport(
            PreviewLoadSurface::MainWindow,
            message,
        ))
    };

    for _ in 0..3 {
        drop(browser.update(panel(PreviewImageViewportMessage::ZoomedIn)));
    }
    drop(
        browser.update(panel(PreviewImageViewportMessage::PanStarted(
            Point::ORIGIN,
        ))),
    );
    drop(
        browser.update(panel(PreviewImageViewportMessage::PointerMoved(
            Point::new(10_000.0, 10_000.0),
        ))),
    );

    // 拖到底：图片边缘停在侧边的边缘上（按窗口的大小算会远得多）。
    let size = browser.main_window_preview_viewport();
    let (fit_width, fit_height) = bennu_preview::preview::image_preview_size(size, 1, 1);
    let viewport = browser.preview_engine.image_viewports.panel;
    let slack = |scaled: f32, side: f32| ((scaled - side) / 2.0).max(0.0);
    assert!(viewport.is_zoomed());
    assert_eq!(
        viewport.offset,
        Point::new(
            slack(fit_width * viewport.scale, size.width),
            slack(fit_height * viewport.scale, size.height),
        )
    );
    assert_eq!(
        browser.preview_engine.image_viewports.window,
        ImagePreviewViewport::default()
    );
}

// 引擎经 Err 还回的变体必须都有宿主处理者，否则宿主的 unreachable 分支会 panic。
// 载荷复杂的变体（文档、远程缓存、加载结果）由各自的流程测试覆盖。
#[test]
fn every_message_the_engine_returns_has_a_host_handler() {
    let path = PathBuf::from("/workspace/photo.png");
    let mut browser = browser_with_image(&path);

    for message in [
        PreviewMessage::RenderedPreviewModeSelected(
            bennu_preview::text_preview::RenderedPreviewMode::Raw,
        ),
        PreviewMessage::TextFileChanged { document: 7 },
        PreviewMessage::PreviewTreeDirectoryToggled(0),
        PreviewMessage::FolderEntryOpened {
            path: PathBuf::from("/workspace/notes.txt"),
            kind: FileKind::File,
        },
        PreviewMessage::PreviewImageViewport(
            PreviewLoadSurface::StandaloneWindow,
            PreviewImageViewportMessage::FitRequested,
        ),
        PreviewMessage::ImageStepRequested(bennu_preview::preview_message::ImageStep::Next),
        PreviewMessage::PreviewWindowPresented(bennu_ui_types::window::Id::unique()),
    ] {
        drop(browser.update(Message::Preview(message)));
    }
}

#[test]
fn end_action_button_cycles_the_three_main_app_modes_and_reaches_the_engine() {
    use bennu_preview::preview_config::MediaEndAction;
    let mut browser = browser_with_image(Path::new("/workspace/song.flac"));
    for expected in [
        MediaEndAction::Repeat,
        MediaEndAction::Next,
        MediaEndAction::Stop,
    ] {
        drop(browser.update(Message::Preview(PreviewMessage::MediaEndActionCycled)));
        assert_eq!(browser.user_config.media_end_action, expected);
        assert_eq!(browser.preview_engine.media_settings.end_action, expected);
    }
}

#[test]
fn next_track_request_for_a_track_no_longer_selected_does_nothing() {
    let mut browser = browser_with_image(Path::new("/workspace/photo.png"));
    let selected_before = browser.tab().selected.clone();
    drop(
        browser.update(Message::Preview(PreviewMessage::MediaNextRequested(
            PathBuf::from("/workspace/elsewhere.mp3"),
            bennu_preview::preview_loading::PreviewPathKind::Audio,
        ))),
    );
    assert_eq!(browser.tab().selected, selected_before);
    assert!(browser.preview_engine.queued_media.is_none());
}

/// 文件夹预览里双击：文件夹、能浏览的压缩包让主窗口进入；文件交给默认程序，主窗口不动。
#[test]
fn opening_from_the_folder_preview_enters_folders_and_archives_in_the_main_window() {
    let root = PathBuf::from("/workspace");
    for (path, kind, enters) in [
        (root.join("src"), FileKind::Directory, true),
        (root.join("backup.zip"), FileKind::File, true),
        (root.join("notes.txt"), FileKind::File, false),
    ] {
        let (mut browser, _) = FileBrowser::new(ui_thread_startup_config());
        drop(browser.navigate_to(root.clone(), crate::model::NavigationMode::RecordHistory));

        drop(
            browser.update(Message::Preview(PreviewMessage::FolderEntryOpened {
                path: path.clone(),
                kind,
            })),
        );

        let expected = if enters { path } else { root.clone() };
        assert_eq!(
            browser.tab().location,
            crate::model::BrowserLocation::Directory(expected)
        );
    }
}

/// 不能预览不是错误：类型不支持的文件显示文件卡片（加载中 → 卡片），不再是警告。
#[test]
fn unsupported_files_open_the_file_card_not_an_error() {
    let path = PathBuf::from("/workspace/luks-test.img");
    let mut browser = browser_with_image(&path);

    drop(browser.open_preview_for_resolved_path(path.clone(), FileKind::File));

    assert!(matches!(
        &browser.preview_engine.preview,
        Some(PreviewState::Loading(loading)) if *loading == path
    ));
}

/// 大小关是唯一的检查：超过上限的文件不进它的加载管线，显示文件卡片。
#[test]
fn files_over_the_limit_never_start_their_loader() {
    let path = PathBuf::from("/workspace/big.pdf");
    let mut browser = browser_with_image(&path);
    let limit = browser.user_config.preview_size_limits.document_bytes;

    drop(browser.open_preview_for_resolved_path(path.clone(), FileKind::File));
    drop(browser.update(size_measured(&browser, limit + 1)));

    assert!(browser.preview_engine.pending_document_preview.is_none());
    assert!(matches!(
        &browser.preview_engine.preview,
        Some(PreviewState::Loading(loading)) if *loading == path
    ));
}

/// 远程文件先量后下：超限不下载；没超限时只有空格窗口下载，面板直接读挂载路径。
#[test]
fn remote_files_are_measured_before_they_are_downloaded() {
    use crate::app::main_window_preview::PreviewLoadSurface;
    use crate::sidebar_devices::SidebarDeviceEntry;
    use desktop_linux::{StorageDeviceAccess, StorageDeviceId};

    let path = PathBuf::from("/run/user/1000/gvfs/dav/report.pdf");
    let opened = |surface, size: u64| {
        let mut browser = browser_with_image(&path);
        browser.sidebar_devices.devices = vec![SidebarDeviceEntry {
            id: StorageDeviceId::new("gvfs"),
            uuid: None,
            label: "gvfs".to_owned(),
            detail: None,
            size_bytes: 0,
            mount_points: vec![PathBuf::from("/run/user/1000/gvfs")],
            access: StorageDeviceAccess::RemoteFilesystem,
            locked: false,
            can_mount: true,
            can_unmount: true,
            removal: None,
        }];
        browser.preview_engine.preview_load_surface = surface;
        drop(browser.open_preview_for_resolved_path(path.clone(), FileKind::File));
        assert!(matches!(
            browser.preview_engine.preview,
            Some(PreviewState::Loading(_))
        ));
        drop(browser.update(size_measured(&browser, size)));
        browser
    };
    let limit = ui_thread_startup_config()
        .preview_size_limits
        .document_bytes;

    let too_large = opened(PreviewLoadSurface::StandaloneWindow, limit + 1);
    assert!(matches!(
        too_large.preview_engine.preview,
        Some(PreviewState::Loading(_))
    ));
    assert!(too_large.preview_engine.pending_document_preview.is_none());

    let window = opened(PreviewLoadSurface::StandaloneWindow, 1024);
    assert!(matches!(
        window.preview_engine.preview,
        Some(PreviewState::DownloadingRemoteFile(_))
    ));

    let panel = opened(PreviewLoadSurface::MainWindow, 1024);
    assert!(panel.preview_engine.pending_document_preview.is_some());
}

/// 回车、双击打开的正是在预览的视频：预览先停下，不和播放器同时出声。
#[test]
fn opening_the_previewed_video_pauses_the_preview() {
    use bennu_preview::preview::{VideoPreviewPlayback, VideoPreviewPlaybackStatus};

    let path = PathBuf::from("/workspace/clip.mkv");
    let (mut browser, _) = FileBrowser::new(ui_thread_startup_config());
    let mut playback = VideoPreviewPlayback::ready(
        path.clone(),
        Some(std::time::Duration::from_secs(60)),
        false,
    );
    playback.status = VideoPreviewPlaybackStatus::Playing;
    browser.preview_engine.video_preview = Some(playback);

    drop(browser.open_path(path));

    assert_eq!(
        browser
            .preview_engine
            .video_preview
            .as_ref()
            .map(|playback| playback.status),
        Some(VideoPreviewPlaybackStatus::Paused)
    );
}
