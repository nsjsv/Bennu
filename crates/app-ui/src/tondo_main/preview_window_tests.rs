//! 预览窗口照状态机报给 Tondo：开着才报、多大、全屏；要改大小时换一次「改成这么大」；窗口那边的事换成状态机的消息。

use std::cell::RefCell;
use std::collections::HashMap;

use bennu_preview::engine::video_fullscreen::VideoFullscreen;
use bennu_preview::preview::{
    PreviewSize, PreviewWindowProfile, VideoPreviewPlayback, VideoPreviewPlaybackStatus,
};
use tondo::Parent;
use tondo_ui::{WindowState, MAIN_WINDOW};

use super::{window, window_id, PreviewWindowShell};
use crate::app::FileBrowser;
use crate::model::Message;
use crate::tondo_main::{MainShell, Pictures};

pub(in crate::tondo_main) fn shell() -> MainShell {
    shell_with(crate::config::default_user_config())
}

pub(in crate::tondo_main) fn shell_with(user_config: crate::config::UserConfig) -> MainShell {
    let (browser, _) = FileBrowser::new(user_config);
    MainShell {
        browser,
        executor: tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("测试里建得了运行时")
            .into(),
        handle: None,
        boot: None,
        listening: HashMap::new(),
        pictures: Pictures::default(),
        window_state: WindowState::default(),
        focus_reported: false,
        search_focused: false,
        search_requests: 0,
        rename_focus: None,
        filter_panel: None,
        thumbnails: RefCell::default(),
        preview_window: PreviewWindowShell::default(),
        articles: Vec::new(),
        screen: None,
        last_notice: RefCell::default(),
        clipboard_writes: Vec::new(),
        clipboard_read: None,
        paste_reply: None,
        files_over: None,
        activation: None,
        format_reply: None,
        keyboard_menu: false,
        key_instead: None,
        content_keyboard: false,
        launch_tokens: Default::default(),
    }
}

/// 状态机说预览窗口开着，内容区 600×400。
fn opened(shell: &mut MainShell) -> bennu_ui_types::window::Id {
    let id = bennu_ui_types::window::Id::unique();
    let engine = &mut shell.browser.preview_engine;
    engine.preview_window = Some(id);
    engine.preview_window_profile = PreviewWindowProfile::Regular;
    engine.preview_size = PreviewSize {
        width: 600.0,
        height: 400.0,
    };
    id
}

#[test]
fn the_preview_window_is_reported_while_open_with_its_header_under_the_main_window() {
    let mut shell = shell();
    assert!(window(&shell).is_none(), "没开就不报");
    let id = opened(&mut shell);
    let reported = window(&shell).expect("开着");
    assert_eq!(reported.id, id.number());
    assert_eq!(reported.size, (600, 448), "内容区加上顶栏");
    assert_eq!(reported.min_size, (420, 308));
    assert_eq!(reported.parent, Some(Parent::Window(tondo_ui::MAIN_WINDOW)));
    assert!(!reported.fullscreen);
    shell.browser.preview_engine.video_fullscreen = Some(VideoFullscreen::PreviewWindow);
    assert!(window(&shell).expect("开着").fullscreen, "视频全屏");
}

#[test]
fn each_new_size_the_engine_asks_for_is_one_resize() {
    let mut shell = shell();
    opened(&mut shell);
    let wanted = PreviewSize {
        width: 800.0,
        height: 450.0,
    };
    shell.browser.preview_engine.pending_preview_resize = Some(wanted);
    shell.preview_window.follow(&shell.browser.preview_engine);
    let first = window(&shell).expect("开着").resize.expect("要改大小");
    assert_eq!(first.size(), (800, 498));
    shell.preview_window.follow(&shell.browser.preview_engine);
    assert_eq!(
        window(&shell).expect("开着").resize,
        Some(first.clone()),
        "还是同一次"
    );
    // 窗口改好了（状态机不再等），之后又要同样大：是新的一次。
    shell.browser.preview_engine.pending_preview_resize = None;
    shell.preview_window.follow(&shell.browser.preview_engine);
    shell.browser.preview_engine.pending_preview_resize = Some(wanted);
    shell.preview_window.follow(&shell.browser.preview_engine);
    let again = window(&shell).expect("开着").resize.expect("要改大小");
    assert_eq!(again.size(), first.size());
    assert_ne!(again, first);
}

#[test]
fn the_window_size_becomes_the_content_size_and_losing_focus_closes_an_unpinned_window() {
    let mut shell = shell();
    opened(&mut shell);
    shell.browser.preview_engine.pending_preview_resize = Some(PreviewSize {
        width: 800.0,
        height: 450.0,
    });
    // 窗口管理器给了别的大小：照它，不再等。
    shell.preview_window_resized((700, 548));
    let engine = &shell.browser.preview_engine;
    assert_eq!(engine.pending_preview_resize, None);
    assert_eq!(
        engine.preview_size,
        PreviewSize {
            width: 700.0,
            height: 500.0,
        }
    );

    // 刚开、窗口管理器没给焦点：不算失焦。
    let inactive = WindowState {
        active: false,
        ..WindowState::default()
    };
    shell.preview_window_state(inactive);
    assert!(shell.browser.preview_engine.preview_window.is_some());
    shell.preview_window_state(WindowState::default());
    assert!(shell.browser.preview_engine.preview_window.is_some());
    shell.preview_window_state(inactive);
    assert!(
        shell.browser.preview_engine.preview_window.is_none(),
        "没固定，失焦就关"
    );
    assert!(window(&shell).is_none());
}

#[test]
fn the_preview_measures_the_screen_the_platform_reported() {
    use tondo_ui::App;
    let mut shell = shell();
    let (reply, answer) = futures::channel::oneshot::channel();
    shell.perform(crate::ui_request::UiRequest::MeasureDisplay(reply));
    assert!(
        futures::executor::block_on(answer).is_err(),
        "平台还没说过：量不了"
    );
    shell.screen(
        tondo_ui::MAIN_WINDOW,
        tondo::Screen {
            pixels: (2560, 1440),
            scale: 1.5,
        },
    );
    let (reply, answer) = futures::channel::oneshot::channel();
    shell.perform(crate::ui_request::UiRequest::MeasureDisplay(reply));
    let display = futures::executor::block_on(answer)
        .expect("量到了")
        .expect("有屏幕");
    assert_eq!(display.pixels, bennu_ui_types::Size::new(2560, 1440));
    assert_eq!(display.scale_factor, 1.5);
}

#[test]
fn the_window_showing_a_playing_video_keeps_the_screen_awake() {
    use tondo_ui::App;
    let mut shell = shell();
    let mut playback = VideoPreviewPlayback::ready("/videos/clip.mp4".into(), None, false);
    playback.status = VideoPreviewPlaybackStatus::Playing;
    shell.browser.preview_engine.video_preview = Some(playback);
    let awake = |shell: &MainShell| -> Vec<bool> {
        shell
            .windows()
            .iter()
            .map(|window| window.keep_awake.is_some())
            .collect()
    };
    assert_eq!(awake(&shell), [true], "在停靠栏放：主窗口拿着");
    opened(&mut shell);
    assert_eq!(awake(&shell), [false, true], "预览窗口开着：它拿着");
    shell
        .browser
        .preview_engine
        .video_preview
        .as_mut()
        .expect("刚放进去")
        .status = VideoPreviewPlaybackStatus::Paused;
    assert_eq!(awake(&shell), [false, false], "暂停了谁都不拿");
}

#[test]
fn the_gpu_paints_videos_right_away_and_the_rest_as_chosen_in_the_settings() {
    use crate::startup_rendering::StartupRenderingBackend;
    use bennu_tondo::GpuUse;
    use tondo_ui::{App, Rendering};
    let mut shell = shell();
    shell
        .browser
        .start_rendering_with(StartupRenderingBackend::Vulkan);
    let painted_by = |shell: &MainShell| {
        let preview = window_id(&shell.browser.preview_engine);
        [Some(MAIN_WINDOW), preview]
            .map(|window| window.map_or(Rendering::Cpu, |window| shell.rendering(window)))
    };
    assert_eq!(
        painted_by(&shell),
        [Rendering::Auto, Rendering::Cpu],
        "默认是智能"
    );
    let playback = VideoPreviewPlayback::ready("/videos/clip.mp4".into(), None, false);
    shell.browser.preview_engine.video_preview = Some(playback);
    assert_eq!(painted_by(&shell), [Rendering::Gpu, Rendering::Cpu]);
    opened(&mut shell);
    assert_eq!(painted_by(&shell), [Rendering::Auto, Rendering::Gpu]);
    drop(shell.browser.update(Message::GpuUseSelected(GpuUse::Off)));
    assert_eq!(
        painted_by(&shell),
        [Rendering::Cpu, Rendering::Gpu],
        "关了视频照样用显卡"
    );
    shell.browser.preview_engine.video_preview = None;
    drop(
        shell
            .browser
            .update(Message::GpuUseSelected(GpuUse::Always)),
    );
    assert_eq!(
        painted_by(&shell),
        [Rendering::Gpu, Rendering::Gpu],
        "马上换"
    );
    shell
        .browser
        .start_rendering_with(StartupRenderingBackend::Software);
    assert_eq!(
        painted_by(&shell),
        [Rendering::Cpu, Rendering::Cpu],
        "启动时没试通显卡"
    );
}
