use std::path::PathBuf;
use std::time::Duration;

use super::*;
use crate::config;
use crate::model::{
    Message, PreviewContent, PreviewMessage, PreviewSize,
    PreviewState, PreviewWindowProfile, SettingsCategory, SettingsSubpage, WindowFrameState,
};
use bennu_preview::animated_image_preview::{
    AnimatedImageFrame, AnimatedImagePlayback, AnimatedImagePreview,
};
use bennu_preview::engine::preview_window_settings;
use bennu_preview::preview::PreviewBottomControlsState;
use bennu_preview::window_shell::HEADER_BAR_HEIGHT;

const FLOAT_TOLERANCE: f32 = 0.01;

fn clamped_image_size(width: u32, height: u32) -> PreviewSize {
    clamp_preview_size_to_minimum(
        PreviewWindowProfile::Image,
        image_preview_size_from_dimensions(width, height),
    )
}

fn clamped_video_size(width: u32, height: u32) -> PreviewSize {
    clamp_preview_size_to_minimum(
        PreviewWindowProfile::Video,
        video_preview_size_from_frame(width, height),
    )
}

fn assert_close(actual: f32, expected: f32) {
    assert!(
        (actual - expected).abs() <= FLOAT_TOLERANCE,
        "expected {actual} to be within {FLOAT_TOLERANCE} of {expected}"
    );
}

#[test]
fn every_window_adds_its_header_bar_on_top_of_the_content_size() {
    // 预览窗的 PreviewSize 只指内容区：按图片比例算出的尺寸不被常驻顶栏挤歪。
    let content_size = default_preview_size(PreviewWindowProfile::Regular);
    let preview = preview_window_settings(
        PreviewWindowProfile::Regular,
        content_size,
        &preview_window_identity(None),
    );
    assert!(!preview.decorations);
    assert_close(preview.size.width, content_size.width);
    assert_close(preview.size.height, content_size.height + HEADER_BAR_HEIGHT);
    let min_content = preview_min_size(PreviewWindowProfile::Regular);
    let min_window = preview.min_size.expect("preview window has a minimum size");
    assert_close(min_window.height, min_content.height + HEADER_BAR_HEIGHT);
}

#[test]
fn preview_resize_takes_the_header_bar_off_the_client_area() {
    let actual = preview_content_size_from_window(PreviewWindowProfile::Image, 900.0, 700.0);

    assert_close(actual.width, 900.0);
    assert_close(actual.height, 700.0 - HEADER_BAR_HEIGHT);
}

/// 视频预览窗：内容区 640×700，底部控制条在内容区最下面 REVEAL_HEIGHT 内淡入。
fn browser_with_video_preview() -> (FileBrowser, window::Id) {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let preview_window = window::Id::unique();
    browser.preview_engine.preview_window = Some(preview_window);
    browser.preview_engine.preview_window_profile = PreviewWindowProfile::Video;
    browser.preview_engine.preview = Some(PreviewState::Ready(PreviewContent::Video {
        path: PathBuf::from("clip.mp4"),
        details: std::sync::Arc::new(bennu_preview::preview::VideoPreviewDetails {
            len: 1,
            probe: bennu_preview::video_preview::VideoProbe {
                duration: Some(Duration::from_secs(10)),
                ..Default::default()
            },
            subtitles: Vec::new(),
        }),
        frame: None,
    }));
    browser.preview_engine.preview_size = PreviewSize {
        width: 640.0,
        height: 700.0,
    };
    (browser, preview_window)
}

/// 指针的窗口 y 坐标：内容区在常驻顶栏下面。
const BOTTOM_CONTROLS_TOP: f32 =
    HEADER_BAR_HEIGHT + 700.0 - PreviewBottomControlsState::REVEAL_HEIGHT;

fn bottom_controls_visible(browser: &FileBrowser) -> bool {
    browser
        .preview_engine
        .preview_window_bottom_controls
        .target_is_visible()
}

#[test]
fn preview_bottom_controls_follow_the_pointer_in_the_content_area_below_the_header() {
    let (mut browser, preview_window) = browser_with_video_preview();

    drop(browser.update(Message::CursorMoved {
        window: preview_window,
        position: iced::Point::new(8.0, 64.0),
    }));
    assert!(!bottom_controls_visible(&browser));

    drop(browser.update(Message::CursorMoved {
        window: preview_window,
        position: iced::Point::new(8.0, BOTTOM_CONTROLS_TOP),
    }));
    assert!(bottom_controls_visible(&browser));

    // 主窗口的指针不影响预览窗。
    drop(browser.update(Message::CursorMoved {
        window: browser.main_window,
        position: iced::Point::new(8.0, 8.0),
    }));
    assert!(bottom_controls_visible(&browser));

    drop(browser.update(Message::CursorMoved {
        window: preview_window,
        position: iced::Point::new(8.0, BOTTOM_CONTROLS_TOP - 0.1),
    }));
    assert!(!bottom_controls_visible(&browser));

    drop(browser.update(Message::CursorMoved {
        window: preview_window,
        position: iced::Point::new(8.0, BOTTOM_CONTROLS_TOP),
    }));
    drop(browser.update(Message::CursorLeft {
        window: preview_window,
    }));
    assert!(!bottom_controls_visible(&browser));
}

#[test]
fn preview_bottom_controls_reset_when_preview_closes() {
    let (mut browser, preview_window) = browser_with_video_preview();

    drop(browser.update(Message::CursorMoved {
        window: preview_window,
        position: iced::Point::new(8.0, BOTTOM_CONTROLS_TOP),
    }));
    assert!(bottom_controls_visible(&browser));

    drop(browser.close_preview_window());
    assert!(!bottom_controls_visible(&browser));
}

#[test]
fn preview_bottom_controls_retarget_after_client_height_changes() {
    let (mut browser, preview_window) = browser_with_video_preview();

    drop(browser.update(Message::CursorMoved {
        window: preview_window,
        position: iced::Point::new(8.0, BOTTOM_CONTROLS_TOP),
    }));
    assert!(bottom_controls_visible(&browser));

    browser.preview_engine.pending_preview_resize = None;
    drop(browser.handle_auxiliary_window_resized(preview_window, 640.0, 500.0));
    assert!(!bottom_controls_visible(&browser));
}

#[test]
fn initial_preview_bottom_controls_hide_only_without_pointer_interaction() {
    let (mut browser, preview_window) = browser_with_video_preview();

    drop(
        browser
            .preview_engine
            .start_preview_window_initial_controls(),
    );
    assert!(bottom_controls_visible(&browser));
    let initial_generation = browser
        .preview_engine
        .preview_window_initial_controls_generation;
    browser
        .preview_engine
        .hide_preview_window_initial_controls(initial_generation);
    assert!(!bottom_controls_visible(&browser));

    drop(
        browser
            .preview_engine
            .start_preview_window_initial_controls(),
    );
    let stale_generation = browser
        .preview_engine
        .preview_window_initial_controls_generation;
    drop(browser.update(Message::CursorMoved {
        window: preview_window,
        position: iced::Point::new(8.0, BOTTOM_CONTROLS_TOP),
    }));
    assert!(bottom_controls_visible(&browser));
    browser
        .preview_engine
        .hide_preview_window_initial_controls(stale_generation);
    assert!(bottom_controls_visible(&browser));

    let current_generation = browser
        .preview_engine
        .preview_window_initial_controls_generation;
    browser
        .preview_engine
        .hide_preview_window_initial_controls(current_generation);
    assert!(bottom_controls_visible(&browser));

    drop(browser.update(Message::CursorMoved {
        window: preview_window,
        position: iced::Point::new(8.0, BOTTOM_CONTROLS_TOP - 0.1),
    }));
    assert!(!bottom_controls_visible(&browser));
}

fn animated_preview_for_window(duration: Option<Duration>) -> AnimatedImagePreview {
    let path = PathBuf::from("animation.gif");
    AnimatedImagePreview::new(
        path.clone(),
        AnimatedImageFrame {
            path,
            generation: 1,
            position: Duration::ZERO,
            delay: Duration::from_millis(20),
            handle: iced::widget::image::Handle::from_rgba(1, 1, vec![0, 0, 0, 255]),
            width: 1,
            height: 1,
        },
        1,
        duration,
        AnimatedImagePlayback::Animated,
    )
    .expect("animated image preview")
}

#[test]
fn animated_image_bottom_controls_follow_video_visibility_rules() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let preview_window = window::Id::unique();

    browser.preview_engine.preview_window = Some(preview_window);
    browser.preview_engine.preview_window_profile = PreviewWindowProfile::Image;
    browser.preview_engine.preview_size = PreviewSize {
        width: 640.0,
        height: 700.0,
    };
    browser.preview_engine.preview = Some(PreviewState::Ready(PreviewContent::AnimatedImage(
        animated_preview_for_window(Some(Duration::from_secs(10))),
    )));

    drop(
        browser
            .preview_engine
            .start_preview_window_initial_controls(),
    );
    assert!(browser
        .preview_engine
        .preview_window_bottom_controls
        .target_is_visible());
    let initial_generation = browser
        .preview_engine
        .preview_window_initial_controls_generation;
    browser
        .preview_engine
        .hide_preview_window_initial_controls(initial_generation);
    assert!(!browser
        .preview_engine
        .preview_window_bottom_controls
        .target_is_visible());

    drop(
        browser
            .preview_engine
            .start_preview_window_initial_controls(),
    );
    let stale_generation = browser
        .preview_engine
        .preview_window_initial_controls_generation;
    drop(browser.update(Message::CursorMoved {
        window: preview_window,
        position: iced::Point::new(8.0, BOTTOM_CONTROLS_TOP),
    }));
    browser
        .preview_engine
        .hide_preview_window_initial_controls(stale_generation);
    assert!(browser
        .preview_engine
        .preview_window_bottom_controls
        .target_is_visible());

    let current_generation = browser
        .preview_engine
        .preview_window_initial_controls_generation;
    browser
        .preview_engine
        .hide_preview_window_initial_controls(current_generation);
    assert!(browser
        .preview_engine
        .preview_window_bottom_controls
        .target_is_visible());
    drop(browser.update(Message::CursorMoved {
        window: preview_window,
        position: iced::Point::new(8.0, BOTTOM_CONTROLS_TOP - 0.1),
    }));
    assert!(!browser
        .preview_engine
        .preview_window_bottom_controls
        .target_is_visible());

    browser.preview_engine.preview = Some(PreviewState::Ready(PreviewContent::AnimatedImage(
        animated_preview_for_window(None),
    )));
    drop(
        browser
            .preview_engine
            .start_preview_window_initial_controls(),
    );
    assert!(!browser
        .preview_engine
        .preview_window_bottom_controls
        .target_is_visible());
}

#[test]
fn main_window_left_click_clears_global_error_for_captured_and_ignored_events() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let main_window = browser.main_window;

    browser.show_global_error("captured failure");
    drop(browser.update(Message::WindowPointerPressed {
        window: main_window,
        button: iced::mouse::Button::Left,
        status: iced::event::Status::Captured,
    }));
    assert_eq!(browser.current_error(), None);

    browser.show_global_error("ignored failure");
    drop(browser.update(Message::WindowPointerPressed {
        window: main_window,
        button: iced::mouse::Button::Left,
        status: iced::event::Status::Ignored,
    }));
    assert_eq!(browser.current_error(), None);
}

#[test]
fn a_presented_message_for_a_window_that_is_already_gone_keeps_host_focus() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let focused_before = browser.focused_window;
    browser.preview_engine.preview_window = Some(window::Id::unique());

    drop(
        browser.update(Message::Preview(PreviewMessage::PreviewWindowPresented(
            window::Id::unique(),
        ))),
    );

    assert_eq!(browser.focused_window, focused_before);
}

#[test]
fn image_preview_content_area_matches_the_image_size() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());

    drop(
        browser
            .preview_engine
            .open_image_preview_window_for_dimensions(748, 499),
    );

    assert_close(browser.preview_engine.preview_size.width, 748.0);
    assert_close(browser.preview_engine.preview_size.height, 499.0);
}

#[test]
fn maximized_observation_is_isolated_and_removed_when_window_closes() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let preview_window = window::Id::unique();
    browser.preview_engine.preview_window = Some(preview_window);

    drop(browser.accept_window_maximized_observation(preview_window, WindowFrameState::Maximized));
    assert!(browser.maximized_windows.contains(&preview_window));
    assert!(!browser.maximized_windows.contains(&browser.main_window));

    drop(browser.close_preview_window());
    assert!(!browser.maximized_windows.contains(&preview_window));

    drop(browser.accept_window_maximized_observation(preview_window, WindowFrameState::Maximized));
    assert!(!browser.maximized_windows.contains(&preview_window));
}

#[test]
fn system_window_focus_ignores_late_unfocus_from_an_older_window() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let main_window = browser.main_window;
    let settings_window = window::Id::unique();

    assert_eq!(browser.system_focused_window, None);
    drop(browser.handle_window_focused(main_window));
    assert_eq!(browser.system_focused_window, Some(main_window));

    drop(browser.handle_window_focused(settings_window));
    drop(browser.handle_window_unfocused(main_window));
    assert_eq!(browser.system_focused_window, Some(settings_window));
    assert_eq!(browser.focused_window, settings_window);

    drop(browser.handle_window_unfocused(settings_window));
    assert_eq!(browser.system_focused_window, None);
}

#[test]
fn closing_focused_auxiliary_window_clears_system_focus() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let preview_window = window::Id::unique();
    browser.preview_engine.preview_window = Some(preview_window);
    browser.focused_window = preview_window;
    browser.system_focused_window = Some(preview_window);

    drop(browser.close_preview_window());

    assert_eq!(browser.system_focused_window, None);
    assert_eq!(browser.focused_window, browser.main_window);
}

#[test]
fn image_preview_size_fits_large_landscape_to_max_width() {
    let size = clamped_image_size(3_000, 1_000);
    let max_size = image_preview_initial_fit_max_size();

    assert_close(size.width, max_size.width);
    assert!(size.height < max_size.height);
    assert_close(size.width / size.height, 3.0);
}

#[test]
fn image_preview_size_fits_large_portrait_to_max_height() {
    let size = clamped_image_size(1_000, 2_000);
    let max_size = image_preview_initial_fit_max_size();

    assert!(size.width < max_size.width);
    assert_close(size.height, max_size.height);
    assert_close(size.height / size.width, 2.0);
}

#[test]
fn image_preview_size_clamps_small_images_to_minimum_window() {
    let size = clamped_image_size(64, 32);
    let min_size = preview_min_size(PreviewWindowProfile::Image);

    assert_close(size.width, min_size.width);
    assert_close(size.height, min_size.height);
}

#[test]
fn image_preview_size_keeps_medium_landscape_tight() {
    let size = clamped_image_size(748, 499);

    assert_close(size.width, 748.0);
    assert_close(size.height, 499.0);
}

#[test]
fn image_preview_size_keeps_medium_portrait_tight() {
    let size = clamped_image_size(400, 600);

    assert_close(size.width, 400.0);
    assert_close(size.height, 600.0);
}

#[test]
fn animated_image_preview_size_preserves_ratio_at_image_minimum() {
    let size = animated_image_preview_size_from_dimensions(320, 180);
    let min_size = preview_min_size(PreviewWindowProfile::Image);

    assert!(size.width > min_size.width);
    assert_close(size.height, min_size.height);
    assert_close(size.width / size.height, 320.0 / 180.0);
}

#[test]
fn animated_image_preview_size_bounds_extreme_aspect_ratio() {
    let size = animated_image_preview_size_from_dimensions(1, 65_535);
    let min_size = preview_min_size(PreviewWindowProfile::Image);

    assert_close(size.width, min_size.width);
    assert_close(size.height, min_size.height);
}

#[test]
fn video_preview_size_keeps_medium_frame_tight() {
    let size = clamped_video_size(640, 360);

    assert_close(size.width, 640.0);
    assert_close(size.height, 360.0);
}

#[test]
fn video_preview_size_fits_large_portrait_frame_to_max_height() {
    let size = clamped_video_size(720, 1280);
    let max_size = video_preview_initial_fit_max_size();

    assert!(size.width < max_size.width);
    assert_close(size.height, max_size.height);
    assert_close(size.height / size.width, 1280.0 / 720.0);
}

#[test]
fn pinned_preview_survives_main_window_pointer_press() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let preview_window = window::Id::unique();
    browser.preview_engine.preview_window = Some(preview_window);
    browser.preview_engine.preview_window_pinned = true;

    drop(browser.update(Message::WindowPointerPressed {
        window: browser.main_window,
        button: iced::mouse::Button::Left,
        status: iced::event::Status::Ignored,
    }));

    assert_eq!(browser.preview_engine.preview_window, Some(preview_window));
    assert!(browser.preview_engine.preview_window_pinned);
}

#[test]
fn unpinned_preview_closes_on_main_window_pointer_press() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.preview_engine.preview_window = Some(window::Id::unique());

    drop(browser.update(Message::WindowPointerPressed {
        window: browser.main_window,
        button: iced::mouse::Button::Left,
        status: iced::event::Status::Ignored,
    }));

    assert!(browser.preview_engine.preview_window.is_none());
}

#[test]
fn pinned_preview_content_survives_interaction_clears_until_closed() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.preview_engine.preview_window = Some(window::Id::unique());
    browser.preview_engine.preview_window_pinned = true;
    browser.preview_engine.preview = Some(PreviewState::Loading(PathBuf::from("photo.png")));

    browser.preview_engine.clear_preview();
    assert!(browser.preview_engine.preview.is_some());

    drop(browser.close_preview_window());
    assert!(browser.preview_engine.preview.is_none());
    assert!(!browser.preview_engine.preview_window_pinned);
}

#[test]
fn request_preview_without_hover_or_preview_is_noop() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());

    drop(browser.request_preview());

    assert!(browser.preview_engine.preview.is_none());
    assert!(browser.preview_engine.preview_window.is_none());
}

#[test]
fn request_preview_without_hover_closes_open_preview() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.preview_engine.preview_window = Some(window::Id::unique());
    browser.preview_engine.preview_window_pinned = true;
    browser.preview_engine.preview_shown_path = Some(PathBuf::from("photo.png"));
    browser.preview_engine.preview = Some(PreviewState::Loading(PathBuf::from("photo.png")));

    drop(browser.request_preview());

    assert!(browser.preview_engine.preview.is_none());
    assert!(browser.preview_engine.preview_window.is_none());
    assert!(!browser.preview_engine.preview_window_pinned);
}

#[test]
fn request_preview_with_hover_but_no_selection_is_noop() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.hovered_entry = Some(PathBuf::from("note.txt"));

    drop(browser.request_preview());

    assert!(browser.preview_engine.preview.is_none());
    assert!(browser.preview_engine.preview_window.is_none());
}

#[test]
fn request_preview_toggles_closed_for_same_target() {
    let path = PathBuf::from("clip.mp4");
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.preview_engine.preview_window = Some(window::Id::unique());
    browser.hovered_entry = Some(path.clone());
    browser.tab_mut().selected = Some(path.clone());
    browser.preview_engine.preview_shown_path = Some(path);
    browser.preview_engine.preview = Some(PreviewState::Loading(PathBuf::from("clip.mp4")));

    drop(browser.request_preview());

    assert!(browser.preview_engine.preview.is_none());
    assert!(browser.preview_engine.preview_window.is_none());
    assert!(!browser.preview_engine.preview_window_pinned);
}

#[test]
fn pinned_space_switches_to_newly_selected_file_and_keeps_pin() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.preview_engine.preview_window = Some(window::Id::unique());
    browser.preview_engine.preview_window_pinned = true;
    browser.preview_engine.preview_shown_path = Some(PathBuf::from("first.png"));
    browser.preview_engine.preview = Some(PreviewState::Loading(PathBuf::from("first.png")));

    let next = PathBuf::from("second.png");
    browser.hovered_entry = Some(next.clone());
    browser.tab_mut().selected = Some(next.clone());

    drop(browser.request_preview());

    assert_eq!(
        browser.preview_engine.preview_shown_path.as_deref(),
        Some(next.as_path())
    );
    assert!(matches!(
        &browser.preview_engine.preview,
        Some(PreviewState::Loading(path)) if path == &next
    ));
    assert!(browser.preview_engine.preview_window.is_some());
    assert!(browser.preview_engine.preview_window_pinned);
}

#[test]
fn pinned_preview_survives_preview_window_unfocus() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let preview_window = window::Id::unique();
    browser.preview_engine.preview_window = Some(preview_window);
    browser.preview_engine.preview_window_pinned = true;

    drop(browser.update(Message::WindowUnfocused(preview_window)));

    assert_eq!(browser.preview_engine.preview_window, Some(preview_window));
    assert!(browser.preview_engine.preview_window_pinned);
}

#[test]
fn unpinned_preview_closes_when_preview_window_unfocuses() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let preview_window = window::Id::unique();
    browser.preview_engine.preview_window = Some(preview_window);

    // X11 上新开的窗口拿到焦点之前先收到一次失焦：那一次不关。
    drop(browser.update(Message::WindowUnfocused(preview_window)));
    assert_eq!(browser.preview_engine.preview_window, Some(preview_window));

    drop(browser.update(Message::WindowFocused(preview_window)));
    drop(browser.update(Message::WindowUnfocused(preview_window)));

    assert!(browser.preview_engine.preview_window.is_none());
}

#[test]
fn selecting_settings_category_clears_open_subpage() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.selected_settings_category = SettingsCategory::About;
    drop(browser.select_settings_subpage(SettingsSubpage::Logs));
    assert!(matches!(
        browser.settings_subpage,
        Some(SettingsSubpage::Logs)
    ));

    drop(browser.select_settings_category(SettingsCategory::Appearance));

    assert!(browser.settings_subpage.is_none());
    assert_eq!(
        browser.selected_settings_category,
        SettingsCategory::Appearance
    );
}

/// 日志是“关于”下的二级页：读日志跟着这一页走，不跟分类走。
#[test]
fn logs_load_when_their_subpage_opens_not_when_about_opens() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.settings_window = Some(SettingsWindow::open(1.0, None, &[]));

    drop(browser.select_settings_category(SettingsCategory::About));
    assert!(!browser.application_logs.is_loading());

    drop(browser.select_settings_subpage(SettingsSubpage::Logs));
    assert!(browser.application_logs.is_loading());
}

#[test]
fn header_back_button_returns_from_settings_subpage_and_keeps_the_window() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.settings_window = Some(SettingsWindow::open(1.0, None, &[]));
    browser.selected_settings_category = SettingsCategory::About;
    drop(browser.select_settings_subpage(SettingsSubpage::Logs));

    drop(browser.update(Message::SettingsSubpageClosed));

    assert!(browser.settings_subpage.is_none());
    assert_eq!(browser.selected_settings_category, SettingsCategory::About);
    assert!(browser.settings_window.is_some());
}

#[test]
fn escape_returns_from_settings_subpage_before_closing_settings_window() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.settings_window = Some(SettingsWindow::open(1.0, None, &[]));
    browser.selected_settings_category = SettingsCategory::About;
    drop(browser.select_settings_subpage(SettingsSubpage::Logs));

    let escape = || {
        Message::SideWindowKey(
            crate::tondo_windows::SideWindow::Settings,
            crate::shortcuts::KeyPress::named(crate::shortcuts::NamedKey::Escape),
        )
    };
    drop(browser.update(escape()));
    assert!(browser.settings_subpage.is_none());
    assert!(browser.settings_window.is_some());

    drop(browser.update(escape()));
    assert!(browser.settings_window.is_none());
}

/// 窗口图标跟着界面的深浅走：启动时按浅色（系统深浅还没读到），系统换了深浅跟着换，预览以后开的
/// 窗口也换；设置里选了固定的深浅就不再跟系统。
#[test]
fn window_icons_follow_the_appearance_of_the_interface() {
    use bennu_theme::{AppearanceMode, ThemeMode};
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    assert_eq!(browser.window_icon_appearance, AppearanceMode::Light);
    assert!(crate::app_icon::window_icon(browser.window_icon_appearance).is_some());

    drop(browser.update(Message::SystemModeChanged(AppearanceMode::Dark)));
    assert_eq!(browser.window_icon_appearance, AppearanceMode::Dark);
    assert!(browser.preview_engine.window_identity.icon.is_some());

    browser.user_config.theme_mode = ThemeMode::Light;
    drop(browser.update(Message::SystemModeChanged(AppearanceMode::Dark)));
    assert_eq!(browser.window_icon_appearance, AppearanceMode::Light);
}
