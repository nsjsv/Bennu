//! 这个文件按哪种预览打开：看扩展名、系统的类型库、用户的规则，拿不准的看内容。

use super::*;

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
        Err(error) => assert!(error.contains("not a video"), "{error}"),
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
