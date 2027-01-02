use std::collections::BTreeMap;

use tempfile::tempdir;

use super::*;
use crate::document_preview::{DocumentPageView, PageFit, PagedDocumentPreview};
use crate::preview::PreviewSize;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn fake_programs() -> PopplerPrograms {
    let launcher = fixture("fake-poppler");
    PopplerPrograms {
        pdfinfo: launcher.clone(),
        pdftoppm: launcher,
    }
}

fn fake_document_programs() -> DocumentPrograms {
    DocumentPrograms {
        poppler: fake_programs(),
        office: OfficePrograms::default(),
    }
}

fn request(path: PathBuf, max_file_bytes: u64) -> DocumentPrepareRequest {
    DocumentPrepareRequest {
        key: crate::document_preview::DocumentPreviewRequestKey {
            source_path: path,
            document_generation: 9,
        },
        max_file_bytes,
        cancellation: CancellationToken::new(),
    }
}

#[tokio::test]
async fn fake_pdfinfo_success_uses_two_strict_metadata_passes() {
    let directory = tempdir().unwrap();
    let source = directory.path().join("valid-fake.pdf");
    tokio::fs::write(&source, b"fixture").await.unwrap();

    let outcome =
        prepare_document_with_programs(request(source, 1024), fake_document_programs()).await;
    let DocumentPrepareOutcome::Ready(prepared) = outcome else {
        panic!("expected prepared fake PDF");
    };

    assert_eq!(prepared.pages.len(), 2);
    assert_eq!(
        (prepared.pages[0].width, prepared.pages[0].height),
        (600.0, 800.0)
    );
    assert_eq!(
        (prepared.pages[1].width, prepared.pages[1].height),
        (600.0, 400.0)
    );
}

#[tokio::test]
async fn missing_and_nonzero_poppler_are_bounded_preview_failures() {
    let directory = tempdir().unwrap();
    let missing_source = directory.path().join("missing.pdf");
    tokio::fs::write(&missing_source, b"fixture").await.unwrap();
    let missing_programs = PopplerPrograms {
        pdfinfo: directory.path().join("does-not-exist"),
        pdftoppm: directory.path().join("does-not-exist"),
    };
    let missing = prepare_document_with_programs(
        request(missing_source, 1024),
        DocumentPrograms {
            poppler: missing_programs,
            office: OfficePrograms::default(),
        },
    )
    .await;
    let DocumentPrepareOutcome::Failed(_, missing_error) = missing else {
        panic!("expected missing Poppler failure");
    };
    assert!(missing_error.contains("requires Poppler"));

    let failure_source = directory.path().join("failure.pdf");
    tokio::fs::write(&failure_source, b"fixture").await.unwrap();
    let failed =
        prepare_document_with_programs(request(failure_source, 1024), fake_document_programs())
            .await;
    let DocumentPrepareOutcome::Failed(_, failure_error) = failed else {
        panic!("expected nonzero Poppler failure");
    };
    assert!(failure_error.starts_with("Could not inspect PDF: pdfinfo failed:"));
    assert!(failure_error.contains("fixture failure detail"));
    assert!(!failure_error.contains('\u{1}'));
}

#[test]
fn pdf_inspection_errors_follow_the_tool_error_kind() {
    let pdf = Path::new("/home/user/report.pdf");
    assert_eq!(
        pdf_inspection_error(pdf, DocumentToolError::NotFound),
        "PDF preview requires Poppler. Install the poppler package."
    );
    for (said, shown) in [
        (
            "pdfinfo failed: Command Line Error: Incorrect password",
            "“report.pdf” needs a password",
        ),
        (
            "pdfinfo failed: Syntax Error: Couldn't read xref table",
            "“report.pdf” cannot be opened: it is damaged, or not a PDF",
        ),
        (
            "pdfinfo failed: fixture failure",
            "Could not inspect PDF: pdfinfo failed: fixture failure",
        ),
    ] {
        assert_eq!(
            pdf_inspection_error(pdf, DocumentToolError::Failed(said.to_owned())),
            shown
        );
    }
}

#[tokio::test]
async fn child_runner_times_out_cancels_and_rejects_excess_output() {
    let directory = tempdir().unwrap();
    let programs = fake_programs();
    let cancellation = CancellationToken::new();
    let timeout_source = directory.path().join("timeout.pdf");
    tokio::fs::write(&timeout_source, b"fixture").await.unwrap();
    let timeout = run_poppler_command(
        &programs.pdfinfo,
        &timeout_source,
        &[timeout_source.clone().into_os_string()],
        "pdfinfo",
        Duration::from_millis(40),
        1024,
        1024,
        &cancellation,
        None,
    )
    .await
    .expect_err("timeout");
    assert!(timeout.into_message().contains("timed out"));

    let cancel_source = directory.path().join("timeout.pdf");
    let cancel = CancellationToken::new();
    let cancel_signal = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(40)).await;
        cancel_signal.cancel();
    });
    let cancelled = run_poppler_command(
        &programs.pdfinfo,
        &cancel_source,
        &[cancel_source.clone().into_os_string()],
        "pdfinfo",
        Duration::from_secs(2),
        1024,
        1024,
        &cancel,
        None,
    )
    .await
    .unwrap();
    assert!(cancelled.is_none());

    let output_source = directory.path().join("output-limit.pdf");
    tokio::fs::write(&output_source, b"fixture").await.unwrap();
    let output_error = run_poppler_command(
        &programs.pdfinfo,
        &output_source,
        &[output_source.clone().into_os_string()],
        "pdfinfo",
        Duration::from_secs(2),
        32,
        32,
        &CancellationToken::new(),
        None,
    )
    .await
    .expect_err("excess output");
    assert!(output_error.into_message().contains("stdout exceeded"));
}

#[tokio::test]
async fn real_poppler_parses_rotated_crop_boxes_and_renders_only_requested_pages() {
    let source = fixture("mixed-crop-rotation.pdf");
    let outcome =
        prepare_document_with_programs(request(source, 1024 * 1024), DocumentPrograms::default())
            .await;
    let DocumentPrepareOutcome::Ready(prepared) = outcome else {
        panic!("expected real PDF preparation");
    };
    assert_eq!(prepared.pages.len(), 2);
    assert_eq!(
        (prepared.pages[0].width, prepared.pages[0].height),
        (500.0, 600.0)
    );
    assert_eq!(
        (prepared.pages[1].width, prepared.pages[1].height),
        (400.0, 600.0)
    );

    let size = PreviewSize {
        width: 720.0,
        height: 440.0,
    };
    let mut preview = PagedDocumentPreview::new(
        prepared,
        CancellationToken::new(),
        size,
        PageFit::Width,
        1.0,
    )
    .unwrap();
    let requests = preview.drain_render_requests(2);
    assert_eq!(requests.len(), 2);
    let mut ratios = BTreeMap::new();
    for page_request in &requests {
        let rendered = render_document_page_inner(page_request, &PopplerPrograms::default())
            .await
            .unwrap()
            .expect("rendered page");
        ratios.insert(
            rendered.key.page_index,
            rendered.width as f64 / rendered.height as f64,
        );
        assert_eq!(
            (rendered.width, rendered.height),
            (page_request.plan.width, page_request.plan.height)
        );
        assert!(preview.accept_page_outcome(DocumentPageRenderOutcome::Ready(rendered)));
        assert!(matches!(
            preview.page_view(page_request.key.page_index),
            DocumentPageView::Ready(_)
        ));
    }
    assert!((ratios[&0] - 500.0 / 600.0).abs() < 0.01);
    assert!((ratios[&1] - 400.0 / 600.0).abs() < 0.01);
}

#[tokio::test]
async fn a_password_protected_pdf_says_it_needs_a_password() {
    let outcome = prepare_document_with_programs(
        request(fixture("encrypted.pdf"), 1024 * 1024),
        DocumentPrograms::default(),
    )
    .await;
    let DocumentPrepareOutcome::Failed(_, error) = outcome else {
        panic!("expected encrypted PDF failure");
    };

    assert_eq!(error, "“encrypted.pdf” needs a password");
}

#[tokio::test]
async fn pdf_restricted_only_by_owner_password_still_previews() {
    let outcome = prepare_document_with_programs(
        request(fixture("owner-encrypted.pdf"), 1024 * 1024),
        DocumentPrograms::default(),
    )
    .await;
    let DocumentPrepareOutcome::Ready(prepared) = outcome else {
        panic!("expected owner-encrypted PDF preparation");
    };

    assert_eq!(prepared.pages.len(), 1);
    assert_eq!(
        (prepared.pages[0].width, prepared.pages[0].height),
        (300.0, 200.0)
    );
}
