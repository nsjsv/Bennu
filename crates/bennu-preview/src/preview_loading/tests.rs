mod classify;

use file_core::{
    create_archive_with_progress, ArchiveCompressionLevel, ArchiveCreationRequest, ArchiveFormat,
};
use tempfile::tempdir;
use tokio_util::sync::CancellationToken;

use crate::text_preview::TextPreviewFormat;

use super::*;

fn default_rules() -> crate::preview_config::PreviewExtensionRules {
    crate::preview_config::PreviewExtensionRules::default_rules()
}

#[test]
fn only_images_documents_and_databases_have_a_size_limit_and_zero_lifts_it() {
    let mut limits = crate::preview_config::PreviewFileSizeLimits::with_default_limits();
    limits.image_bytes = 10;
    assert_eq!(PreviewPathKind::Image.size_limit(limits), 10);
    assert_eq!(PreviewPathKind::Text.size_limit(limits), 0);
    assert_eq!(PreviewPathKind::Video.size_limit(limits), 0);
    limits.image_bytes = 0;
    assert_eq!(PreviewPathKind::Image.size_limit(limits), 0);
}

/// 不能预览不是错误：类型不支持的文件、特殊条目都给文件卡片（名字、类型、大小）。
#[tokio::test]
async fn files_without_a_preview_get_a_file_card_not_an_error() {
    let temp_dir = tempdir().expect("temp dir");
    let disk_image = temp_dir.path().join("luks-test.img");
    std::fs::write(&disk_image, vec![0_u8; 4096]).expect("write disk image");

    let content = load_preview(
        disk_image.clone(),
        FileKind::File,
        &default_rules(),
        ScanOptions::default(),
    )
    .await
    .expect("file card");
    let PreviewContent::FileFacts(facts) = content else {
        panic!("expected a file card, got {content:?}");
    };
    assert_eq!(facts.path, disk_image);
    assert_eq!(facts.kind, FileKind::File);
    assert_eq!(facts.size, Some(4096));
    assert!(facts.type_name.is_some_and(|name| !name.is_empty()));

    for kind in [FileKind::Symlink, FileKind::Other] {
        let path = temp_dir.path().join("special");
        let content = load_preview(path.clone(), kind, &default_rules(), ScanOptions::default())
            .await
            .expect("file card");
        let PreviewContent::FileFacts(facts) = content else {
            panic!("expected a file card, got {content:?}");
        };
        assert_eq!(
            facts,
            FileFacts {
                path,
                kind,
                type_name: Some(file_kind_label(kind)),
                size: None,
            }
        );
    }
}

#[tokio::test]
async fn load_preview_reads_zip_archive_tree() {
    let temp_dir = tempdir().expect("temp dir");
    let archive_path = temp_dir.path().join("sample.zip");
    write_test_archive(&archive_path, ArchiveFormat::Zip).await;

    let preview_content = load_preview(
        archive_path.clone(),
        FileKind::File,
        &default_rules(),
        ScanOptions::default(),
    )
    .await
    .expect("zip archive preview");

    let PreviewContent::Archive {
        entries, summary, ..
    } = preview_content
    else {
        panic!("expected archive preview");
    };

    assert_preview_tree_entry(&entries[0], "src", FileKind::Directory, 0, None);
    assert_preview_tree_entry(&entries[1], "main.rs", FileKind::File, 1, Some(0));
    assert_preview_tree_entry(&entries[2], "README.md", FileKind::File, 0, None);
    assert!(entries[0].is_expanded);
    // 文件夹的大小是里面文件加起来；总计数文件、文件夹，带包本身大小算压缩率。
    let file_bytes = entries[1].len.expect("file size") + entries[2].len.expect("file size");
    assert_eq!(entries[0].len, entries[1].len);
    assert!(entries[1].modified.is_some());
    assert_eq!((summary.files, summary.folders), (2, 1));
    assert_eq!(summary.unpacked_bytes, file_bytes);
    assert_eq!(
        summary.archive_bytes,
        std::fs::metadata(&archive_path).unwrap().len()
    );
}

/// 不再只列前 500 条：超过的也全在。
#[tokio::test]
async fn archive_preview_keeps_every_member() {
    let temp_dir = tempdir().expect("temp dir");
    let source = temp_dir.path().join("data");
    std::fs::create_dir(&source).expect("create source");
    for index in 0..600 {
        std::fs::write(source.join(format!("{index:03}.txt")), "x").expect("write member");
    }
    let archive_path = temp_dir.path().join("many.zip");
    create_archive_with_progress(
        ArchiveCreationRequest {
            sources: [source].into(),
            target: archive_path.clone(),
            format: ArchiveFormat::Zip,
            compression_level: ArchiveCompressionLevel::Balanced,
            password: None,
            volume_size: None,
        },
        CancellationToken::new(),
        |_| {},
    )
    .await
    .expect("create archive");

    let preview_content = load_preview(
        archive_path,
        FileKind::File,
        &default_rules(),
        ScanOptions::default(),
    )
    .await
    .expect("archive preview");
    let PreviewContent::Archive {
        entries, summary, ..
    } = preview_content
    else {
        panic!("expected archive preview");
    };
    assert_eq!(entries.len(), 601);
    assert_eq!(summary.files, 600);
    assert_eq!(entries[0].len, Some(600));
}

#[tokio::test]
async fn load_preview_reads_directory_top_layer_only() {
    let temp_dir = tempdir().expect("temp dir");
    let nested_dir = temp_dir.path().join("src");
    std::fs::create_dir(&nested_dir).expect("create nested dir");
    std::fs::write(nested_dir.join("main.rs"), "fn main() {}\n").expect("write nested file");
    std::fs::write(temp_dir.path().join("README.md"), "# sample\n").expect("write readme");

    let preview_content = load_preview(
        temp_dir.path().to_path_buf(),
        FileKind::Directory,
        &default_rules(),
        ScanOptions::default(),
    )
    .await
    .expect("directory preview");

    let PreviewContent::Folder(folder) = preview_content else {
        panic!("expected folder preview");
    };

    let entries = folder.entries();
    let names = entries
        .iter()
        .map(|node| (node.name.as_str(), node.kind))
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        [("src", FileKind::Directory), ("README.md", FileKind::File)]
    );
    assert_eq!(entries[0].path, nested_dir);
    // 打开前（`begin` 之前）还没展开、没读孩子。
    let src = entries[0].folder.as_deref().expect("folder state");
    assert!(!src.expanded);
    assert!(matches!(
        src.listing,
        crate::folder_preview::FolderListing::NotLoaded
    ));
}

#[tokio::test]
async fn load_directory_preview_children_reads_expanded_layer() {
    let temp_dir = tempdir().expect("temp dir");
    let nested_dir = temp_dir.path().join("src");
    std::fs::create_dir(&nested_dir).expect("create nested dir");
    std::fs::create_dir(nested_dir.join("deeper")).expect("create deeper dir");
    std::fs::write(nested_dir.join("main.rs"), "fn main() {}\n").expect("write nested file");

    let children = load_directory_preview_children(nested_dir, ScanOptions::default())
        .await
        .expect("directory preview children");
    let child_names = children
        .iter()
        .map(|entry| entry.name().to_string_lossy().into_owned())
        .collect::<Vec<_>>();

    assert_eq!(child_names, vec!["deeper".to_owned(), "main.rs".to_owned()]);
}

#[tokio::test]
async fn load_preview_reads_gzip_tar_archive_tree() {
    let temp_dir = tempdir().expect("temp dir");
    let archive_path = temp_dir.path().join("sample.tar.gz");
    write_test_archive(&archive_path, ArchiveFormat::TarGz).await;

    let preview_content = load_preview(
        archive_path,
        FileKind::File,
        &default_rules(),
        ScanOptions::default(),
    )
    .await
    .expect("tar.gz archive preview");

    let PreviewContent::Archive { entries, .. } = preview_content else {
        panic!("expected archive preview");
    };

    assert_preview_tree_entry(&entries[0], "src", FileKind::Directory, 0, None);
    assert_preview_tree_entry(&entries[1], "main.rs", FileKind::File, 1, Some(0));
    assert_preview_tree_entry(&entries[2], "README.md", FileKind::File, 0, None);
}

#[tokio::test]
async fn load_preview_keeps_utf8_text_preview() {
    let temp_dir = tempdir().expect("temp dir");
    let text_path = temp_dir.path().join("note.txt");
    std::fs::write(&text_path, "hello\n").expect("write text file");

    let preview_content = load_preview(
        text_path,
        FileKind::File,
        &default_rules(),
        ScanOptions::default(),
    )
    .await
    .expect("text preview");

    let PreviewContent::Text { opened, .. } = preview_content else {
        panic!("expected text preview");
    };
    let rows: Vec<_> = opened
        .batch
        .rows
        .iter()
        .map(|row| row.text.as_str())
        .collect();
    assert_eq!(rows, ["hello"]);
    assert_eq!(opened.format, TextPreviewFormat::Plain);
}

#[tokio::test]
async fn load_preview_renders_markdown_text_preview() {
    let temp_dir = tempdir().expect("temp dir");
    let text_path = temp_dir.path().join("README.md");
    std::fs::write(&text_path, "# Title\n\nHello **world**.\n").expect("write markdown file");

    let preview_content = load_preview(
        text_path,
        FileKind::File,
        &default_rules(),
        ScanOptions::default(),
    )
    .await
    .expect("markdown preview");

    let PreviewContent::Text { opened, .. } = preview_content else {
        panic!("expected text preview");
    };
    assert_eq!(opened.format, TextPreviewFormat::Markdown);
    assert_eq!(
        opened.markdown.as_deref(),
        Some(&tondo_ui::markdown::Document::parse(
            "# Title\n\nHello **world**.\n"
        ))
    );
}

#[tokio::test]
async fn load_preview_cuts_csv_and_tsv_files_into_a_table() {
    let temp_dir = tempdir().expect("temp dir");
    for (name, content) in [
        (
            "people.csv",
            "name,city\nAda,London\nGrace,\"New York, NY\"\n",
        ),
        ("people.tsv", "name\tcity\nAda\tLondon\nGrace\tNew York\n"),
    ] {
        let path = temp_dir.path().join(name);
        std::fs::write(&path, content).expect("write table file");

        let preview_content = load_preview(
            path,
            FileKind::File,
            &default_rules(),
            ScanOptions::default(),
        )
        .await
        .expect("table preview");

        let PreviewContent::Text { opened, .. } = preview_content else {
            panic!("expected text preview for {name}");
        };
        assert_eq!(opened.format, TextPreviewFormat::Delimited, "{name}");
        let table = opened.table.as_deref().expect("parsed table");
        let header: Vec<&str> = table.records.row(0).collect();
        assert_eq!(header, ["name", "city"], "{name}");
        assert_eq!(table.records.len(), 2, "{name}");
    }
}

#[tokio::test]
async fn load_preview_leaves_other_text_files_without_a_table() {
    let temp_dir = tempdir().expect("temp dir");
    let path = temp_dir.path().join("notes.txt");
    std::fs::write(&path, "a,b\n1,2\n").expect("write text file");

    let preview_content = load_preview(
        path,
        FileKind::File,
        &default_rules(),
        ScanOptions::default(),
    )
    .await
    .expect("text preview");

    let PreviewContent::Text { opened, .. } = preview_content else {
        panic!("expected text preview");
    };
    assert_eq!(opened.format, TextPreviewFormat::Plain);
    assert!(opened.table.is_none());
}

/// 仓库里自带的字体。
const SAMPLE_FONT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../tondo/test-data/fonts/FiraSans-Regular.ttf"
);

#[tokio::test]
async fn load_preview_shows_a_font_through_the_decoder_process() {
    let preview_content = load_preview(
        PathBuf::from(SAMPLE_FONT),
        FileKind::File,
        &default_rules(),
        ScanOptions::default(),
    )
    .await
    .expect("font preview");

    let PreviewContent::Font(font) = preview_content else {
        panic!("expected font preview");
    };
    assert_eq!(font.facts.family, "Fira Sans");
    assert!(font.facts.glyph_count > 100);
}

#[tokio::test]
async fn load_preview_reports_a_broken_font_instead_of_a_blank_panel() {
    let temp_dir = tempdir().expect("temp dir");
    let path = temp_dir.path().join("broken.ttf");
    std::fs::write(&path, b"definitely not a font").expect("write broken font");

    let outcome = load_preview(
        path,
        FileKind::File,
        &default_rules(),
        ScanOptions::default(),
    )
    .await;

    assert!(outcome.is_err(), "{outcome:?}");
}

#[tokio::test]
async fn load_preview_reads_a_first_window_of_rows() {
    let temp_dir = tempdir().expect("temp dir");
    let text_path = temp_dir.path().join("large.txt");
    let content = numbered_line_range(0, 150);
    std::fs::write(&text_path, &content).expect("write text file");

    let preview_content = load_preview(
        text_path,
        FileKind::File,
        &default_rules(),
        ScanOptions::default(),
    )
    .await
    .expect("text preview");

    let PreviewContent::Text { opened, .. } = preview_content else {
        panic!("expected text preview");
    };
    // 小文件第一个窗口就读完：150 行全在，最后一行行号 149。
    assert_eq!(opened.batch.rows.len(), 150);
    assert!(opened.batch.at_start && opened.batch.at_end);
    assert_eq!(opened.batch.rows[149].text, "line 149");
    assert_eq!(opened.batch.rows[149].line_number, Some(149));
}

#[tokio::test]
async fn load_preview_splits_a_long_markdown_line_on_character_boundaries() {
    let temp_dir = tempdir().expect("temp dir");
    let text_path = temp_dir.path().join("unicode.md");
    let content = "€".repeat(4 * 1024 * 1024);
    std::fs::write(&text_path, content).expect("write text file");

    let preview_content = load_preview(
        text_path,
        FileKind::File,
        &default_rules(),
        ScanOptions::default(),
    )
    .await
    .expect("text preview");

    let PreviewContent::Text { opened, .. } = preview_content else {
        panic!("expected text preview");
    };
    // 12 MB 的一行：超过 2 MB 不给渲染全文；按约 1 万字节切段，每段都是完整的「€」。
    assert!(opened.markdown.is_none());
    assert!(opened.batch.rows.len() > 1);
    for row in &opened.batch.rows {
        assert!(row.text.chars().all(|character| character == '€'));
        assert!(row.end - row.start <= 10_002);
    }
}

fn numbered_line_range(start: usize, end: usize) -> String {
    let mut content = String::new();
    for index in start..end {
        content.push_str(&format!("line {index}\n"));
    }
    content
}

async fn write_test_archive(path: &Path, format: ArchiveFormat) {
    let source_dir = path
        .parent()
        .expect("archive parent")
        .join("archive-source");
    std::fs::create_dir_all(source_dir.join("src")).expect("create source dir");
    std::fs::write(source_dir.join("src").join("main.rs"), "fn main() {}\n")
        .expect("write nested source");
    std::fs::write(source_dir.join("README.md"), "# sample\n").expect("write readme source");

    create_archive_with_progress(
        ArchiveCreationRequest {
            sources: [source_dir.join("src"), source_dir.join("README.md")].into(),
            target: path.to_path_buf(),
            format,
            compression_level: ArchiveCompressionLevel::Balanced,
            password: None,
            volume_size: None,
        },
        CancellationToken::new(),
        |_| {},
    )
    .await
    .expect("create test archive");
}

fn assert_preview_tree_entry(
    entry: &PreviewTreeEntry,
    name: &str,
    kind: FileKind,
    depth: usize,
    parent: Option<usize>,
) {
    assert_eq!(entry.name, name);
    assert_eq!(entry.kind, kind);
    assert_eq!(entry.depth, depth);
    assert_eq!(entry.parent, parent);
}

#[test]
fn text_and_media_read_on_demand_without_a_size_limit_or_a_local_copy() {
    // 文本按需读取、音视频边读边放、压缩包只列目录：没有大小上限，网络挂载上也不先下载。
    for kind in [
        PreviewPathKind::Text,
        PreviewPathKind::Audio,
        PreviewPathKind::Video,
        PreviewPathKind::Archive,
    ] {
        assert_eq!(kind.size_limit_kind(), None, "{kind:?}");
        assert!(!kind.needs_local_copy(), "{kind:?}");
    }
    for kind in [
        PreviewPathKind::Document,
        PreviewPathKind::Sqlite,
        PreviewPathKind::Image,
    ] {
        assert!(kind.size_limit_kind().is_some(), "{kind:?}");
        assert!(kind.needs_local_copy(), "{kind:?}");
    }
    // 字体映射进解码进程、不整个读进内存，没有上限；解码进程只认本地文件。
    assert_eq!(PreviewPathKind::Font.size_limit_kind(), None);
    assert!(PreviewPathKind::Font.needs_local_copy());
}
