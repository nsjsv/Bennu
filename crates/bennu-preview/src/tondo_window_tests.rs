//! 预览窗口里比停靠栏多出来的：文本的切换和状态栏、动图的进度条、视频进度条上浮出来的画面。

use super::*;
use crate::text_preview::RenderedPreviewMode;
use crate::text_view::TextViewChange;

const WINDOW_WIDTH: u32 = 640;

fn window_with(preview: PreviewState, picture: Option<tondo_ui::Image>) -> Panel {
    let mut engine = test_engine(PreviewLoadSurface::StandaloneWindow);
    engine.preview = Some(preview);
    Panel::sized(engine, picture, WINDOW_WIDTH)
}

fn reading(name: &str, words: &str, format: TextPreviewFormat, width: u32) -> Panel {
    let engine = text_engine(PreviewLoadSurface::StandaloneWindow, name, words, format);
    Panel::sized(engine, None, width)
}

/// 报看得见哪些行是查看器自己的事，这里不看。
fn asked(panel: &Panel) -> Vec<&PreviewMessage> {
    panel
        .runtime
        .app()
        .sent
        .iter()
        .filter(|sent| {
            !matches!(
                sent,
                PreviewMessage::TextViewer(TextViewerEvent::ViewportChanged(_))
            )
        })
        .collect()
}

#[test]
fn a_rendered_file_switches_to_its_raw_text_and_a_plain_one_has_no_switch() {
    let mut markdown = reading(
        "README.md",
        "# Bennu\n",
        TextPreviewFormat::Markdown,
        WINDOW_WIDTH,
    );
    let raw = markdown.find("Raw").expect("能切到原文");
    markdown.click(raw);
    assert!(matches!(
        asked(&markdown)[..],
        [PreviewMessage::RenderedPreviewModeSelected(
            RenderedPreviewMode::Raw
        )]
    ));
    assert!(markdown.find("Wrap Lines").is_none(), "渲染的样子不按行排");

    let mut plain = reading("a.txt", "a\n", TextPreviewFormat::Plain, WINDOW_WIDTH);
    assert!(plain.find("Raw").is_none());
    assert!(plain.find("Wrap Lines").is_some());
}

#[test]
fn the_status_bar_picks_an_encoding_and_adjusts_wrap_and_zoom() {
    let mut panel = reading(
        "a.txt",
        "one\ntwo\n",
        TextPreviewFormat::Plain,
        WINDOW_WIDTH,
    );
    let wrap = panel.find("Wrap Lines").expect("换行");
    panel.click(wrap);
    let zoom = panel.find("100%").expect("缩放");
    panel.click(zoom);
    let encoding = panel.find("UTF-8").expect("编码");
    panel.click(encoding);
    assert!(
        panel.find("GBK · Simplified Chinese").is_some(),
        "列出能选的"
    );
    // 打开时停在现在的编码上，往下一个是 UTF-16LE。
    panel.key(Key::Down, None, Modifiers::default());
    panel.key(Key::Enter, None, Modifiers::default());
    let asked = asked(&panel);
    assert!(
        matches!(
            asked[..],
            [
                PreviewMessage::TextViewer(TextViewerEvent::ChangeView(TextViewChange::ToggleWrap)),
                PreviewMessage::TextViewer(TextViewerEvent::ChangeView(TextViewChange::ZoomReset)),
                PreviewMessage::TextPreviewEncodingSelected(encoding),
            ] if *encoding == encoding_rs::UTF_16LE
        ),
        "{asked:?}"
    );
}

/// 收在哪个宽度随字体走，只看收的次序。
#[test]
fn a_narrowing_window_folds_the_zoom_then_wrap_then_the_encoding_and_keeps_the_position() {
    let mut seen: Vec<[bool; 3]> = (12..=64)
        .rev()
        .map(|tens| {
            let mut panel = reading("a.txt", "one\ntwo\n", TextPreviewFormat::Plain, tens * 10);
            assert!(panel.find("Counting lines…").is_some());
            ["UTF-8", "Wrap Lines", "100%"].map(|words| panel.find(words).is_some())
        })
        .collect();
    seen.dedup();
    assert_eq!(
        seen,
        [
            [true, true, true],
            [true, true, false],
            [true, false, false],
            [false, false, false],
        ]
    );
}

#[test]
fn rendered_markdown_grows_with_ctrl_and_the_wheel() {
    let mut panel = reading(
        "README.md",
        "# Bennu\n\nA file manager.\n",
        TextPreviewFormat::Markdown,
        WINDOW_WIDTH,
    );
    let words = panel.find("A file manager.").expect("正文");
    panel.click(words);
    let ctrl = Modifiers {
        ctrl: true,
        ..Default::default()
    };
    panel.key(Key::Other, Some("="), ctrl);
    let mut send = |event| {
        panel
            .runtime
            .input(MAIN_WINDOW, event, &mut WindowRequests::default());
    };
    send(InputEvent::Modifiers(ctrl));
    send(InputEvent::Scroll {
        x: words.0,
        y: words.1,
        axis: tondo::Axis::Vertical,
        delta: tondo::ScrollDelta::Steps(1.0),
    });
    assert!(matches!(
        asked(&panel)[..],
        [
            PreviewMessage::TextViewer(TextViewerEvent::ChangeView(TextViewChange::ZoomIn)),
            PreviewMessage::TextViewer(TextViewerEvent::ChangeView(TextViewChange::ZoomOut)),
        ]
    ));
}

#[test]
fn an_animated_image_in_the_window_can_be_dragged_to_a_moment() {
    let unknown = window_with(animated(400, 100), Some(red()));
    let bars = |panel: &Panel| {
        panel
            .runtime
            .bounds_of::<tondo_ui::Slider<Host>>(MAIN_WINDOW)
            .len()
    };
    assert_eq!(bars(&unknown), 0, "不知道一共多长就没有进度条");

    let eight_seconds = animated_lasting(400, 100, Some(Duration::from_secs(8)));
    let mut engine = test_engine(PreviewLoadSurface::StandaloneWindow);
    engine.preview = Some(eight_seconds);
    let mut panel = Panel::unsettled(engine, Some(red()), WINDOW_WIDTH);
    panel.frames(30);
    let (_, y) = panel.find("0:00 / 0:08").expect("刚打开时进度条露着");
    let x = f64::from(WINDOW_WIDTH) / 2.0 - 40.0;
    let button = PointerButton::Primary;
    for event in [
        InputEvent::PointerMoved { x, y },
        InputEvent::PointerPressed { x, y, button },
        InputEvent::PointerReleased { x, y, button },
    ] {
        panel
            .runtime
            .input(MAIN_WINDOW, event, &mut WindowRequests::default());
        panel.frames(2);
    }
    assert!(matches!(
        panel.runtime.app().sent[..],
        [
            PreviewMessage::AnimatedImageSeekRequested(seconds),
            PreviewMessage::AnimatedImageSeekCommitted,
        ] if seconds > 2.0 && seconds < 6.0
    ));
}

#[test]
fn pointing_at_a_video_progress_bar_asks_for_pictures_and_says_the_moment() {
    let mut panel = window_with(clip(Some(red_picture())), None);
    let slider = panel
        .runtime
        .bounds_of::<tondo_ui::Slider<Host>>(MAIN_WINDOW)[0];
    let middle = f64::from(slider.x) + f64::from(slider.width) / 2.0;
    panel.runtime.input(
        MAIN_WINDOW,
        InputEvent::PointerMoved {
            x: middle,
            y: f64::from(slider.y + slider.height / 2),
        },
        &mut WindowRequests::default(),
    );
    panel.frames(2);
    assert!(matches!(
        panel.runtime.app().sent[..],
        [PreviewMessage::VideoStoryboardWanted]
    ));
    let (x, y) = panel.find("0:47").expect("浮出那一刻的时间");
    assert!((x - middle).abs() <= 1.0, "正中对着指针");
    assert!(y < f64::from(slider.y), "在进度条上面");
}

#[test]
fn i_toggles_the_facts_of_a_video_in_the_window() {
    let mut panel = window_with(clip(Some(red_picture())), None);
    panel.click((320.0, 60.0));
    panel.key(Key::Other, Some("i"), Modifiers::default());
    assert!(matches!(
        panel.runtime.app().sent[..],
        [
            PreviewMessage::VideoPreviewSurfacePressed,
            PreviewMessage::VideoPreviewInfoToggled,
        ]
    ));
}
