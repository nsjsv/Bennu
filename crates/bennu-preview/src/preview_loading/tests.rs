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
    assert_eq!(entries[0].toggle_rotation_progress, 1.0);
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
            sources: vec![source],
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
    assert_eq!(opened.format(), TextPreviewFormat::Plain);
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
    assert_eq!(opened.format(), TextPreviewFormat::Markdown);
    assert_eq!(
        opened.markdown.as_deref(),
        Some(&crate::markdown_render::RenderedMarkdown::parse(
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
        assert_eq!(opened.format(), TextPreviewFormat::Delimited, "{name}");
        let table = opened.table.as_deref().expect("parsed table");
        assert_eq!(table.columns, ["name", "city"], "{name}");
        assert_eq!(table.rows.len(), 2, "{name}");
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
    assert_eq!(opened.format(), TextPreviewFormat::Plain);
    assert!(opened.table.is_none());
}

/// 仓库里自带的字体（iced 的界面字体）。
const SAMPLE_FONT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../vendor/iced_graphics/fonts/FiraSans-Regular.ttf"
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

#[test]
fn classify_preview_path_matches_preview_dispatch() {
    let rules = default_rules();

    assert_eq!(
        classify_preview_path(Path::new("report.pdf"), &rules),
        Some(PreviewPathKind::Document)
    );
    assert_eq!(
        classify_preview_path(Path::new("report.docx"), &rules),
        Some(PreviewPathKind::Document)
    );
    assert_eq!(
        classify_preview_path(Path::new("bundle.zip"), &rules),
        Some(PreviewPathKind::Archive)
    );
    assert_eq!(
        classify_preview_path(Path::new("bundle.tar.gz"), &rules),
        Some(PreviewPathKind::Archive)
    );
    assert_eq!(
        classify_preview_path(Path::new("backup.db3"), &rules),
        Some(PreviewPathKind::Sqlite)
    );
    for font in ["face.ttf", "face.OTF", "faces.ttc"] {
        assert_eq!(
            classify_preview_path(Path::new(font), &rules),
            Some(PreviewPathKind::Font),
            "{font}"
        );
    }
    // 网页字体解码进程不认：不预览，只给文件卡片。
    for web_font in ["face.woff", "face.woff2"] {
        assert_eq!(
            classify_preview_path(Path::new(web_font), &rules),
            None,
            "{web_font}"
        );
    }
    assert_eq!(
        classify_preview_path(Path::new("clip.mp4"), &rules),
        Some(PreviewPathKind::Video)
    );
    assert_eq!(
        classify_preview_path(Path::new("song.flac"), &rules),
        Some(PreviewPathKind::Audio)
    );
    assert_eq!(
        classify_preview_path(Path::new("animation.gif"), &rules),
        Some(PreviewPathKind::Image)
    );
    assert_eq!(
        classify_preview_path(Path::new("photo.png"), &rules),
        Some(PreviewPathKind::Image)
    );
    assert_eq!(
        classify_preview_path(Path::new("notes.txt"), &rules),
        Some(PreviewPathKind::Text)
    );
    // 名字认不出的先当文本，打开时看内容定论。
    assert_eq!(
        classify_preview_path(Path::new("data.unknownext"), &rules),
        Some(PreviewPathKind::Text)
    );
}

#[test]
fn classify_preview_path_asks_the_type_library_for_text() {
    let rules = default_rules();
    for name in [
        "Makefile",
        "Dockerfile",
        "README",
        "main.go",
        "init.lua",
        "build-script",
        // TypeScript 与 MPEG-TS 同名，名字定不下来，交给内容。
        "index.ts",
    ] {
        assert_eq!(
            classify_preview_path(Path::new(name), &rules),
            Some(PreviewPathKind::Text),
            "{name}"
        );
    }
    // 名字已确定是非文本类型的不预览。
    assert_eq!(classify_preview_path(Path::new("libfoo.so"), &rules), None);
}

#[test]
fn classify_preview_path_asks_the_type_library_for_audio() {
    let rules = default_rules();
    let classify = |name: &str| classify_preview_path(Path::new(name), &rules);
    for name in [
        "a.mp3", "a.flac", "a.m4a", "a.opus", "a.wma", "a.ape", "a.aiff", "a.mka", "a.wv",
    ] {
        assert_eq!(classify(name), Some(PreviewPathKind::Audio), "{name}");
    }
    // 播放列表不是音频数据：m3u 声明继承 text/plain，走文本；pls 不预览。
    assert_eq!(classify("list.m3u"), Some(PreviewPathKind::Text));
    assert_eq!(classify("list.pls"), None);
    // 视频排在音频前面。
    assert_eq!(classify("clip.mp4"), Some(PreviewPathKind::Video));
    // 没后缀不为音频读内容，仍归文本兜底。
    assert_eq!(classify("track01"), Some(PreviewPathKind::Text));
}

#[test]
fn classify_preview_path_asks_the_type_library_for_video() {
    let rules = default_rules();
    let classify = |name: &str| classify_preview_path(Path::new(name), &rules);
    for name in [
        "a.mkv", "a.m2ts", "a.mts", "a.flv", "a.wmv", "a.mpg", "a.vob", "a.3gp", "a.ogv", "a.rmvb",
        "a.asf",
    ] {
        assert_eq!(classify(name), Some(PreviewPathKind::Video), "{name}");
    }
    // .ogg 的候选里音频、视频都有：归音频。
    assert_eq!(classify("a.ogg"), Some(PreviewPathKind::Audio));
    // .ts 名字定不下来：先当文本放行，打开时看内容。
    assert_eq!(classify("clip.ts"), Some(PreviewPathKind::Text));
}

/// 五个 188 字节的 MPEG-TS 包，同步字节 0x47 打头。
fn transport_stream_bytes() -> Vec<u8> {
    let mut bytes = vec![0; 188 * 5];
    for packet in bytes.chunks_mut(188) {
        packet[0] = 0x47;
    }
    bytes
}

#[tokio::test]
async fn ambiguous_ts_opens_as_video_or_text_by_content() {
    let temp_dir = tempdir().expect("temp dir");
    let recording = temp_dir.path().join("recording.ts");
    std::fs::write(&recording, transport_stream_bytes()).expect("write recording");
    let code = temp_dir.path().join("component.ts");
    std::fs::write(&code, "export const answer: number = 42;\n").expect("write code");
    let open = |path: PathBuf, rules: PreviewExtensionRules| async move {
        load_preview(path, FileKind::File, &rules, ScanOptions::default()).await
    };

    // 内容是 MPEG-TS：交给视频加载（这几个包只有同步字节，ffprobe 读不出画面就报视频错误；
    // 没装 ffmpeg 时是安装提示），不是文本加载的「二进制数据」。
    match open(recording.clone(), default_rules()).await {
        Err(error) => assert!(error.contains("video file"), "{error}"),
        Ok(content) => assert!(
            matches!(content, PreviewContent::ToolRequired { .. }),
            "{content:?}"
        ),
    }
    let content = open(code, default_rules()).await.expect("text preview");
    assert!(
        matches!(content, PreviewContent::Text { .. }),
        "{content:?}"
    );

    // 用户把 ts 列为额外文本后缀：压过内容，按文本判（这份字节不是文字）。
    let mut rules = default_rules();
    rules.text.push("ts".to_owned());
    assert!(open(recording, rules).await.is_err());
}

#[tokio::test]
async fn videos_are_probed_once_and_picture_less_ones_open_as_audio() {
    use crate::video_preview::test_fixtures::video_fixture;
    let temp_dir = tempdir().expect("temp dir");
    let Some(movie) = video_fixture(
        temp_dir.path(),
        "movie.mkv",
        "320x240",
        1,
        &["-f", "lavfi", "-i", "sine=duration=1", "-c:a", "aac"],
    ) else {
        return;
    };
    let open = |path: PathBuf| async move {
        load_preview(
            path,
            FileKind::File,
            &default_rules(),
            ScanOptions::default(),
        )
        .await
        .expect("preview")
    };
    match open(movie).await {
        PreviewContent::Video { details, .. } => {
            let video = details.probe.video.as_ref().expect("picture");
            assert_eq!((video.width, video.height), (320, 240));
            assert_eq!(details.probe.audio_tracks.len(), 1);
        }
        other => panic!("{other:?}"),
    }

    // 只有音轨的 .mp4（类型库按名字算视频）按音频预览打开。
    let voice = temp_dir.path().join("voice.mp4");
    let status = std::process::Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "sine=duration=1",
        ])
        .args(["-c:a", "aac"])
        .arg(&voice)
        .status()
        .expect("run ffmpeg");
    assert!(status.success());
    assert!(matches!(open(voice).await, PreviewContent::Audio { .. }));
}

#[tokio::test]
async fn load_preview_dispatches_type_library_audio_to_the_audio_loader() {
    let temp_dir = tempdir().expect("temp dir");
    let audio_path = temp_dir.path().join("broken.opus");
    std::fs::write(&audio_path, b"not really opus").expect("write audio fixture");

    let outcome = load_preview(
        audio_path,
        FileKind::File,
        &default_rules(),
        ScanOptions::default(),
    )
    .await;

    // 走的是音频加载（读不出音频信息；没装 ffmpeg 时是安装提示），不是文本加载（“二进制数据”）。
    match outcome {
        Err(error) => assert!(error.contains("audio file"), "{error}"),
        Ok(content) => assert!(
            matches!(content, PreviewContent::ToolRequired { .. }),
            "{content:?}"
        ),
    }
}

#[test]
fn classify_preview_path_follows_user_rules_replacing_builtins() {
    use crate::preview_config::PreviewExtensionRules;

    // 图片按类型库认（HEIC、RAW 都算），额外后缀直接算，画不出来的 XCF 不算。
    let mut rules = default_rules();
    for path in ["photo.png", "phone.HEIC", "shot.cr2", "vector.svg"] {
        assert_eq!(
            classify_preview_path(Path::new(path), &rules),
            Some(PreviewPathKind::Image),
            "{path}"
        );
    }
    assert_eq!(
        classify_preview_path(Path::new("drawing.xcf"), &rules),
        None
    );
    rules.image.push("xcf".to_owned());
    assert_eq!(
        classify_preview_path(Path::new("drawing.xcf"), &rules),
        Some(PreviewPathKind::Image)
    );

    // 自定义后缀加入视频列表后按视频预览。
    let mut rules = default_rules();
    rules.video.push("dat".to_owned());
    assert_eq!(
        classify_preview_path(Path::new("media.DAT"), &rules),
        Some(PreviewPathKind::Video)
    );

    // 同一后缀命中多个列表时，dispatch 顺序决定类型（文档优先）。
    let mut rules = PreviewExtensionRules::default_rules();
    rules.document.push("dat".to_owned());
    rules.text.push("dat".to_owned());
    assert_eq!(
        classify_preview_path(Path::new("a.dat"), &rules),
        Some(PreviewPathKind::Document)
    );

    // 额外音频后缀压过类型库的结论（xyz 在类型库里是化学结构文件）。
    let mut rules = default_rules();
    rules.audio.push("xyz".to_owned());
    assert_eq!(
        classify_preview_path(Path::new("a.xyz"), &rules),
        Some(PreviewPathKind::Audio)
    );

    // 额外文本后缀压过类型库的非文本结论。
    let mut rules = default_rules();
    rules.text.push("so".to_owned());
    assert_eq!(
        classify_preview_path(Path::new("libfoo.so"), &rules),
        Some(PreviewPathKind::Text)
    );

    // 清空全部列表后，文本、图片、音频仍由类型库认，替换式的类型不再预览。
    let empty = PreviewExtensionRules::default();
    assert_eq!(
        classify_preview_path(Path::new("photo.png"), &empty),
        Some(PreviewPathKind::Image)
    );
    assert_eq!(classify_preview_path(Path::new("notes.pdf"), &empty), None);
    assert_eq!(
        classify_preview_path(Path::new("song.flac"), &empty),
        Some(PreviewPathKind::Audio)
    );
    assert_eq!(
        classify_preview_path(Path::new("notes.txt"), &empty),
        Some(PreviewPathKind::Text)
    );
}

#[tokio::test]
async fn load_preview_sniffs_custom_archive_extension_by_content() {
    let temp_dir = tempdir().expect("temp dir");
    let archive_path = temp_dir.path().join("sample.datpack");
    write_test_archive(&archive_path, ArchiveFormat::Zip).await;

    let mut rules = default_rules();
    rules.archive.push("datpack".to_owned());
    let preview_content =
        load_preview(archive_path, FileKind::File, &rules, ScanOptions::default())
            .await
            .expect("custom archive extension preview");

    assert!(matches!(preview_content, PreviewContent::Archive { .. }));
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
            sources: vec![source_dir.join("src"), source_dir.join("README.md")],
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
