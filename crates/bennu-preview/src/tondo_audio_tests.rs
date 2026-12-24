//! 预览窗口里的一首歌：封面、歌名、歌词怎么摆，波形当进度条。停靠栏里的在 `tondo_panel_tests.rs`。

use super::*;

/// 预览窗口打开一首歌时多大（逻辑像素）。
const WINDOW: (u32, u32) = (760, 440);

/// 有封面、长名字、放到一半、波形算好了的一首歌，窗口里画出来。
fn played(
    engine: PreviewEngine,
    cover: Option<tondo_ui::Image>,
    (width, height): (u32, u32),
    theme: tondo_ui::Theme,
) -> Panel {
    let mut runtime = Runtime::new(Host {
        engine,
        sent: Vec::new(),
        picture: cover,
        sized: None,
        theme,
    });
    runtime.configure(MAIN_WINDOW, Size { width, height }, 1.0);
    let mut panel = Panel {
        runtime,
        canvas: Canvas::new(width, height),
        now: Instant::now(),
    };
    panel.settle();
    panel
}

fn window_engine(preview: PreviewState, (width, height): (u32, u32)) -> PreviewEngine {
    let mut engine = test_engine(PreviewLoadSurface::StandaloneWindow);
    engine.preview = Some(preview);
    engine.preview_size = PreviewSize {
        width: width as f32,
        height: height as f32,
    };
    engine
}

/// 起起伏伏的一段波形。
fn waveform() -> crate::preview::AudioAnalysis {
    let mut analysis =
        crate::preview::AudioAnalysis::new(PathBuf::from("/music/morning.flac"), 1024);
    let levels = (0..600)
        .map(|index| {
            let along = index as f32 / 600.0;
            let swell = (along * 9.0).sin().abs() * (1.0 - (along - 0.5).abs());
            (0.08 + swell * (0.5 + 0.5 * (index as f32 * 1.7).sin().abs())).min(1.0)
        })
        .collect();
    analysis.waveform =
        crate::preview::AudioAnalysisState::Ready(Arc::new(crate::audio_preview::AudioWaveform {
            levels,
            duration: Duration::from_secs(185),
        }));
    analysis
}

/// 十句带时间轴的歌词，每句 10 秒。
fn song_with_lyrics() -> PreviewState {
    let PreviewState::Ready(PreviewContent::Audio {
        path,
        details,
        cover,
        ..
    }) = song()
    else {
        unreachable!("song() 是一首歌");
    };
    let lines = (0..10)
        .map(|index| crate::audio_preview::LyricLine {
            time: Duration::from_secs(index * 10),
            text: format!("Line {index}"),
        })
        .collect();
    PreviewState::Ready(PreviewContent::Audio {
        path,
        details,
        cover,
        lyrics: Some(Arc::new(crate::audio_preview::AudioLyrics::Synced(lines))),
    })
}

#[test]
fn in_the_window_a_song_shows_its_lyrics_beside_the_name_and_a_click_on_a_line_seeks_there() {
    let mut panel = Panel::sized(window_engine(song_with_lyrics(), (748, 400)), None, 748);
    let (title_x, _) = panel.find("Morning").expect("歌名");
    let (line_x, _) = panel.find("Line 0").expect("第一句");
    assert!(line_x > title_x, "宽窗口里歌词在名字右边");

    // 放到第五句：整列往上滑，第五句到了中间，第一句滑出去。
    let (_, line_4_at_start) = panel.find("Line 4").expect("第五句");
    let mut later = window_engine(song_with_lyrics(), (748, 400));
    let mut playback =
        crate::preview::AudioPreviewPlayback::ready(PathBuf::from("/music/morning.flac"));
    playback.position = Duration::from_secs(41);
    later.audio_preview = Some(playback);
    let mut playing = Panel::sized(later, None, 748);
    let (_, line_4) = playing.find("Line 4").expect("第五句");
    let (_, line_0) = playing.find("Line 0").expect("第一句还在树里");
    assert!(
        line_4 < line_4_at_start,
        "整列往上滑了：{line_4_at_start} → {line_4}"
    );
    assert!(line_0 < 20.0, "第一句滑到上面去了：{line_0}");

    let line = panel.find("Line 2").expect("第三句");
    panel.click(line);
    assert!(
        matches!(
            panel.runtime.app().sent[..],
            [PreviewMessage::AudioLyricsLineSelected(2)]
        ),
        "{:?}",
        panel.runtime.app().sent
    );
}

#[test]
fn in_the_window_the_waveform_is_the_progress_bar_and_a_click_seeks_there() {
    let mut engine = window_engine(song(), (748, 400));
    engine.audio_analysis = Some(waveform());
    let mut panel = Panel::sized(engine, None, 748);
    // 切换在波形下面那行时间的中间：波形在它上面。
    let (_, switch_y) = panel.find("Waveform").expect("能切换两种图");
    panel.click((374.0, switch_y - 50.0));
    let sent = &panel.runtime.app().sent;
    assert!(
        matches!(
            sent[..],
            [
                PreviewMessage::AudioPreviewSeekRequested(seconds),
                PreviewMessage::AudioPreviewSeekCommitted,
            ] if (seconds - 92.5).abs() < 2.0
        ),
        "{sent:?}"
    );
}

/// 调样子用：窗口里的几种歌深浅各一张，存到 `TONDO_SHOTS` 指的目录（默认 /tmp/tondo-shots）。封面用
/// `TONDO_COVER` 指的图片。默认不跑：`cargo test -p bennu-preview audio_shots -- --ignored`。
#[test]
#[ignore = "调样子时手动跑"]
#[allow(clippy::disallowed_methods, reason = "封面是调样子的人自己指的")]
fn audio_shots() {
    let dir = std::env::var_os("TONDO_SHOTS")
        .map_or_else(|| PathBuf::from("/tmp/tondo-shots"), PathBuf::from);
    std::fs::create_dir_all(&dir).expect("建得了目录");
    let cover = std::env::var_os("TONDO_COVER").map(|path| {
        let picture = image::open(path).expect("读得了封面").to_rgba8();
        let (width, height) = picture.dimensions();
        tondo_ui::Image::from_rgba(width, height, picture.into_raw()).expect("每像素四个字节")
    });
    let long_name = |preview: PreviewState| {
        let PreviewState::Ready(PreviewContent::Audio {
            path,
            mut details,
            lyrics,
            ..
        }) = preview
        else {
            unreachable!("都是一首歌");
        };
        details.probe.tags.title = Some("Suite bergamasque, L. 75: III. Clair de lune".to_owned());
        details.probe.tags.artist = Some("Daniel Barenboim, Claude Debussy".to_owned());
        details.probe.tags.album = Some("Encores".to_owned());
        details.probe.stream.codec = Some("FLAC".to_owned());
        details.probe.stream.sample_rate = Some(192_000);
        details.probe.stream.bit_depth = Some(24);
        details.probe.stream.channels = Some(2);
        details.len = 165_000_000;
        PreviewState::Ready(PreviewContent::Audio {
            path,
            details,
            cover: Some(a_thumbnail()),
            lyrics,
        })
    };
    for (name, preview, size, cover) in [
        ("cover", long_name(song()), WINDOW, cover.clone()),
        ("no-cover", song(), WINDOW, None),
        (
            "lyrics",
            long_name(song_with_lyrics()),
            WINDOW,
            cover.clone(),
        ),
        ("small", long_name(song()), (420, 300), cover.clone()),
        ("tall", long_name(song()), (460, 720), cover.clone()),
        (
            "tall-lyrics",
            long_name(song_with_lyrics()),
            (460, 820),
            cover.clone(),
        ),
    ] {
        for (shade, theme) in [
            ("dark", tondo_ui::Theme::dark()),
            ("light", tondo_ui::Theme::light()),
        ] {
            let mut engine = window_engine(preview.clone(), size);
            let mut playback =
                crate::preview::AudioPreviewPlayback::ready(PathBuf::from("/music/morning.flac"));
            playback.position = Duration::from_secs(62);
            engine.audio_preview = Some(playback);
            engine.audio_analysis = Some(waveform());
            let panel = played(engine, cover.clone(), size, theme);
            let (width, height) = (panel.canvas.width(), panel.canvas.height());
            let under = if shade == "dark" { 34 } else { 246 };
            let mut rgb = Vec::with_capacity((width * height * 3) as usize);
            for y in 0..height {
                for x in 0..width {
                    let [r, g, b, a] = panel.canvas.rgba_at(x, y);
                    let keep = 255 - u32::from(a);
                    rgb.extend(
                        [r, g, b].map(|channel| (u32::from(channel) + under * keep / 255) as u8),
                    );
                }
            }
            let file = dir.join(format!("audio-{name}-{shade}.png"));
            image::save_buffer(file, &rgb, width, height, image::ColorType::Rgb8)
                .expect("写得了图片");
        }
    }
}
