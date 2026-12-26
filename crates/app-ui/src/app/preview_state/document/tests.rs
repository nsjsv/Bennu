#![allow(clippy::disallowed_methods, reason = "测试只解自己造的、自己产出的文件")]
use std::sync::Arc;

use file_core::FileKind;
use tempfile::tempdir;

use super::*;
use crate::config;
use crate::model::{BrowserViewMode, PreviewState};
use bennu_preview::document_preview::{
    DocumentPageRenderResult, DocumentPageRequestKey, DocumentPageSize, DocumentPageView,
    DocumentPrepareOutcome, DocumentPreviewWorkspace, PreparedDocumentPreview,
};
use bennu_preview::engine::PreviewLoadSurface;

fn prepare_current_document(browser: &mut FileBrowser, source: PathBuf, page_count: usize) {
    drop(browser.start_document_preview(source.clone()));
    let key = browser
        .preview_engine
        .pending_document_preview
        .as_ref()
        .unwrap()
        .key
        .clone();
    let workspace = Arc::new(DocumentPreviewWorkspace::for_pdf(source));
    let prepared = PreparedDocumentPreview {
        key,
        workspace,
        pages: vec![DocumentPageSize::from_crop_box(600.0, 800.0, 0).unwrap(); page_count],
    };
    drop(browser.accept_document_preview_prepared(DocumentPrepareOutcome::Ready(prepared)));
}

#[test]
fn office_document_dispatch_enters_the_typed_document_pipeline() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let source = PathBuf::from("/tmp/report.DOCX");

    drop(browser.open_preview_for_resolved_path(source.clone(), FileKind::File));
    // 文档有大小上限：先量，量完才进文档管线。
    assert!(browser.preview_engine.pending_document_preview.is_none());
    drop(
        browser.update(crate::app::preview_state::tests::size_measured(
            &browser, 1024,
        )),
    );

    assert!(matches!(
        browser.preview_engine.preview,
        Some(PreviewState::Loading(ref path)) if path == &source
    ));
    assert_eq!(
        browser
            .preview_engine
            .pending_document_preview
            .as_ref()
            .unwrap()
            .key
            .source_path,
        source
    );
    assert!(browser.preview_engine.text_preview_document.is_none());
}

#[test]
fn office_prepare_failure_stays_local_and_never_falls_back_to_text() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let source = PathBuf::from("/tmp/broken.docx");
    drop(browser.start_document_preview(source));
    let key = browser
        .preview_engine
        .pending_document_preview
        .as_ref()
        .unwrap()
        .key
        .clone();

    drop(
        browser.accept_document_preview_prepared(DocumentPrepareOutcome::Failed(
            key,
            "Could not convert Office document: broken fixture".to_owned(),
        )),
    );

    assert!(matches!(
        browser.preview_engine.preview,
        Some(PreviewState::Error(ref error)) if error.contains("Office document")
    ));
    assert!(browser.preview_engine.text_preview_document.is_none());
    assert!(browser.current_error().is_none());
}

#[test]
fn same_path_reopen_rejects_old_prepare_generation() {
    let directory = tempdir().unwrap();
    let source = directory.path().join("same.pdf");
    std::fs::write(&source, b"pdf").unwrap();
    let (mut browser, _) = FileBrowser::new(config::default_user_config());

    drop(browser.start_document_preview(source.clone()));
    let first = browser
        .preview_engine
        .pending_document_preview
        .as_ref()
        .unwrap()
        .key
        .clone();
    browser.preview_engine.clear_preview();
    drop(browser.start_document_preview(source.clone()));
    let second = browser
        .preview_engine
        .pending_document_preview
        .as_ref()
        .unwrap()
        .key
        .clone();
    assert_ne!(first.document_generation, second.document_generation);

    drop(
        browser.accept_document_preview_prepared(DocumentPrepareOutcome::Failed(
            first,
            "old failure".to_owned(),
        )),
    );
    assert!(matches!(
        browser.preview_engine.preview,
        Some(PreviewState::Loading(ref path)) if path == &source
    ));
    assert_eq!(
        browser
            .preview_engine
            .pending_document_preview
            .as_ref()
            .unwrap()
            .key,
        second
    );
}

#[test]
fn clear_preview_cancels_pending_and_ready_document_tokens() {
    let directory = tempdir().unwrap();
    let source = directory.path().join("cancel.pdf");
    let (mut browser, _) = FileBrowser::new(config::default_user_config());

    drop(browser.start_document_preview(source.clone()));
    let pending_token = browser
        .preview_engine
        .pending_document_preview
        .as_ref()
        .unwrap()
        .cancellation
        .clone();
    browser.preview_engine.clear_preview();
    assert!(pending_token.is_cancelled());

    prepare_current_document(&mut browser, source, 2);
    let ready_token = browser
        .preview_engine
        .active_document_preview_mut()
        .unwrap()
        .document_cancellation();
    browser.preview_engine.clear_preview();
    assert!(ready_token.is_cancelled());
}

#[test]
fn stale_page_and_scroll_are_rejected_after_width_bucket_resize() {
    let directory = tempdir().unwrap();
    let source = directory.path().join("resize.pdf");
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    prepare_current_document(&mut browser, source.clone(), 8);

    let old_viewport_key = browser
        .preview_engine
        .active_document_preview_mut()
        .unwrap()
        .viewport_key();
    let old_page_key = DocumentPageRequestKey {
        render: old_viewport_key.render.clone(),
        page_index: 0,
    };
    browser.preview_engine.preview_size.width = 1100.0;
    drop(browser.fit_preview_to_surface());
    let resized = browser
        .preview_engine
        .active_document_preview_mut()
        .unwrap();
    assert_ne!(resized.render_key(), old_page_key.render);
    let offset_after_resize = resized.viewport_offset();
    let content_height = resized.content_height();

    drop(
        browser.accept_document_page_rendered(DocumentPageRenderOutcome::Ready(
            DocumentPageRenderResult {
                key: old_page_key,
                handle: bennu_preview::picture::Picture::from_rgba(1, 1, vec![0; 4]),
                width: 1,
                height: 1,
                rgba_bytes: 4,
            },
        )),
    );
    drop(browser.handle_document_preview_scrolled(
        old_viewport_key,
        0.0,
        offset_after_resize + 100.0,
        400.0,
        content_height,
    ));

    let document = browser
        .preview_engine
        .active_document_preview_mut()
        .unwrap();
    assert_eq!(document.viewport_offset(), offset_after_resize);
    assert!(!matches!(document.page_view(0), DocumentPageView::Ready(_)));
}

#[test]
fn repeated_same_size_resize_keeps_document_viewport_key() {
    let directory = tempdir().unwrap();
    let source = directory.path().join("same-size.pdf");
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    prepare_current_document(&mut browser, source, 4);
    let old_key = browser
        .preview_engine
        .active_document_preview_mut()
        .unwrap()
        .viewport_key();

    drop(browser.fit_preview_to_surface());

    assert_eq!(
        browser
            .preview_engine
            .active_document_preview_mut()
            .unwrap()
            .viewport_key(),
        old_key
    );
}

#[test]
fn height_resize_advances_only_layout_generation_and_rejects_old_widget_event() {
    let directory = tempdir().unwrap();
    let source = directory.path().join("height.pdf");
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    prepare_current_document(&mut browser, source, 12);

    let old_key = browser
        .preview_engine
        .active_document_preview_mut()
        .unwrap()
        .viewport_key();
    browser.preview_engine.preview_size.height += 120.0;
    drop(browser.fit_preview_to_surface());
    let document = browser
        .preview_engine
        .active_document_preview_mut()
        .unwrap();
    let new_key = document.viewport_key();
    let stable_offset = document.viewport_offset();
    let content_height = document.content_height();
    assert_eq!(old_key.render, new_key.render);
    assert_ne!(old_key.layout_generation, new_key.layout_generation);

    drop(browser.handle_document_preview_scrolled(
        old_key,
        0.0,
        stable_offset + 200.0,
        500.0,
        content_height,
    ));
    assert_eq!(
        browser
            .preview_engine
            .active_document_preview_mut()
            .unwrap()
            .viewport_offset(),
        stable_offset
    );
}

#[test]
fn page_failure_stays_local_and_does_not_touch_global_error() {
    let directory = tempdir().unwrap();
    let source = directory.path().join("failure.pdf");
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    prepare_current_document(&mut browser, source, 2);
    let key = {
        let document = browser
            .preview_engine
            .active_document_preview_mut()
            .unwrap();
        DocumentPageRequestKey {
            render: document.render_key(),
            page_index: document.current_render_pages()[0],
        }
    };

    drop(
        browser.accept_document_page_rendered(DocumentPageRenderOutcome::Failed(
            key,
            "Could not render PDF page: broken page".to_owned(),
        )),
    );

    assert!(browser.current_error().is_none());
    assert!(matches!(
        browser
            .preview_engine
            .active_document_preview_mut()
            .unwrap()
            .page_view(0),
        DocumentPageView::Error(_)
    ));
}

/// 画廊里整页看得全；换到停靠栏的预览面板里，同一份文档照那一格的宽度重排。
#[test]
fn a_document_shows_a_whole_page_in_the_gallery_and_fills_the_panel_width() {
    let directory = tempdir().unwrap();
    let source = directory.path().join("shared.pdf");
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.right_dock.toggle_visible();
    browser.preview_engine.preview_load_surface = PreviewLoadSurface::MainWindow;
    browser.tab_mut().choose_view_mode(BrowserViewMode::Gallery);
    prepare_current_document(&mut browser, source, 1);
    let page_height = |browser: &mut FileBrowser| {
        drop(browser.fit_preview_to_surface());
        let document = browser.preview_engine.active_document_preview_mut();
        document.unwrap().content_height()
    };

    let gallery = browser.preview_surface_viewport();
    let height = page_height(&mut browser);
    assert!(height <= gallery.height && height > gallery.height - 2.0);

    browser.tab_mut().choose_view_mode(BrowserViewMode::List);
    let panel = browser.preview_surface_viewport();
    assert!(panel.width < gallery.width);
    let height = page_height(&mut browser);
    let filled = (panel.width - 24.0) * 800.0 / 600.0;
    assert!((height - filled).abs() < 1.0, "{height} {filled}");
}
