use std::path::{Path, PathBuf};

use super::*;
use crate::config;
use crate::model::{
    BrowserLocation, BrowserPaneId, ListSelection, Message, PreviewMessage, PreviewSize,
    PreviewState, PreviewWindowProfile, SettingsCategory, SettingsSubpage,
};
use crate::tondo_windows::SettingPlace;
use bennu_preview::engine::{preview_window_size_for_content, PreviewLoadSurface};
use bennu_preview::preview_config::PreviewAutoClose;
use bennu_preview::preview_message::ImageStep;
use bennu_preview::window_shell::HEADER_BAR_HEIGHT;
use file_core::{DirectoryEntry, EntryMetadata, FileKind};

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
    let preview = preview_window_size_for_content(content_size);
    assert_close(preview.width, content_size.width);
    assert_close(preview.height, content_size.height + HEADER_BAR_HEIGHT);
}

#[test]
fn preview_resize_takes_the_header_bar_off_the_client_area() {
    let actual = preview_content_size_from_window(PreviewWindowProfile::Image, 900.0, 700.0);

    assert_close(actual.width, 900.0);
    assert_close(actual.height, 700.0 - HEADER_BAR_HEIGHT);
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
fn pinned_preview_content_survives_interaction_clears_until_closed() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.preview_engine.preview_window = Some(window::Id::unique());
    browser.preview_engine.preview_window_pinned = true;
    browser.preview_engine.preview = Some(PreviewState::Loading(PathBuf::from("photo.png")));

    browser.clear_main_window_preview();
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

/// 同一页里又找一处（同一处再来一遍也是），是新的一次；换了一类就不找了。
#[test]
fn seeking_a_setting_again_on_the_same_page_is_a_new_turn() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let seek = |browser: &mut FileBrowser| {
        let place = SettingPlace::Row("Mode".to_owned());
        drop(browser.open_settings_page(SettingsDestination {
            category: SettingsCategory::Appearance,
            place: Some(place),
        }));
        browser.sought_setting.clone().expect("跳过去了").turn
    };
    let first = seek(&mut browser);
    assert_ne!(first, seek(&mut browser));

    drop(browser.select_settings_category(SettingsCategory::About));

    assert!(browser.sought_setting.is_none());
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
    let _runtime = crate::tondo_windows::test_window::executor().enter();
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
    let _runtime = crate::tondo_windows::test_window::executor().enter();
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

    drop(browser.update(Message::SystemLookChanged(
        bennu_theme::SystemLook::reported(true, None),
    )));
    assert_eq!(browser.window_icon_appearance, AppearanceMode::Dark);

    browser.user_config.theme_mode = ThemeMode::Light;
    drop(browser.update(Message::SystemLookChanged(
        bennu_theme::SystemLook::reported(true, None),
    )));
    assert_eq!(browser.window_icon_appearance, AppearanceMode::Light);
}

#[test]
fn a_click_in_the_main_window_clears_the_global_error() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.show_global_error("failure");
    drop(browser.update(Message::MainWindowPressed));
    assert_eq!(browser.current_error(), None);
}

#[test]
fn pinned_preview_survives_a_click_in_the_main_window() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let preview_window = window::Id::unique();
    browser.preview_engine.preview_window = Some(preview_window);
    browser.preview_engine.preview_window_pinned = true;

    drop(browser.update(Message::MainWindowPressed));

    assert_eq!(browser.preview_engine.preview_window, Some(preview_window));
    assert!(browser.preview_engine.preview_window_pinned);
}

#[test]
fn unpinned_preview_closes_on_a_click_in_the_main_window() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.preview_engine.preview_window = Some(window::Id::unique());

    drop(browser.update(Message::MainWindowPressed));

    assert!(browser.preview_engine.preview_window.is_none());
}

/// `/workspace` 里三张图，选中第一张、开着它的预览窗口。
fn browser_previewing_the_first_of_three(auto_close: PreviewAutoClose) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.user_config.preview_auto_close = auto_close;
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/workspace"));
    browser.tab_mut().entries = ["a.png", "b.png", "c.png"]
        .map(|name| {
            DirectoryEntry::new(
                Path::new("/workspace").join(name),
                FileKind::File,
                EntryMetadata::default(),
                false,
            )
        })
        .into_iter()
        .collect();
    select_only(&mut browser, Some(0));
    let shown = PathBuf::from("/workspace/a.png");
    let window = window::Id::unique();
    browser.preview_engine.preview_window = Some(window);
    browser.preview_engine.preview_load_surface = PreviewLoadSurface::StandaloneWindow;
    browser.preview_engine.preview_shown_path = Some(shown.clone());
    browser.preview_engine.preview = Some(PreviewState::Loading(shown));
    drop(browser.update(Message::WindowFocused(window)));
    browser
}

fn select_only(browser: &mut FileBrowser, index: Option<usize>) {
    let chosen = ListSelection {
        ranges: index.map(|index| index..index + 1).into_iter().collect(),
        anchor: index,
        cursor: index,
    };
    drop(browser.update(Message::ListSelectionChosen(BrowserPaneId::PRIMARY, chosen)));
}

#[test]
fn with_focus_loss_off_only_another_selection_closes_the_preview() {
    for next in [Some(1), None] {
        let mut browser = browser_previewing_the_first_of_three(PreviewAutoClose {
            on_focus_loss: false,
            on_file_switch: true,
        });
        let window = browser.preview_engine.preview_window.expect("开着");

        drop(browser.update(Message::WindowUnfocused(window)));
        drop(browser.update(Message::MainWindowPressed));
        select_only(&mut browser, Some(0));
        assert_eq!(browser.preview_engine.preview_window, Some(window));

        select_only(&mut browser, next);
        assert!(browser.preview_engine.preview_window.is_none());
        assert!(browser.preview_engine.preview.is_none());
    }
}

#[test]
fn with_both_off_the_preview_stays_until_space_moves_it() {
    let mut browser = browser_previewing_the_first_of_three(PreviewAutoClose {
        on_focus_loss: false,
        on_file_switch: false,
    });
    let window = browser.preview_engine.preview_window.expect("开着");

    drop(browser.update(Message::WindowUnfocused(window)));
    select_only(&mut browser, Some(1));
    assert_eq!(browser.preview_engine.preview_window, Some(window));
    assert!(browser.preview_engine.preview.is_some(), "不剩空窗口");

    drop(browser.request_preview());
    assert_eq!(
        browser.preview_engine.preview_shown_path.as_deref(),
        Some(Path::new("/workspace/b.png"))
    );
}

/// 固定着换了文件再取消固定：等下一次换文件才关。
#[test]
fn unpinning_does_not_close_a_preview_of_another_file() {
    let mut browser = browser_previewing_the_first_of_three(PreviewAutoClose::default());
    let toggle_pin = || Message::Preview(PreviewMessage::PreviewWindowPinToggled);

    drop(browser.update(toggle_pin()));
    select_only(&mut browser, Some(1));
    drop(browser.update(toggle_pin()));
    assert!(browser.preview_engine.preview_window.is_some());

    select_only(&mut browser, Some(2));
    assert!(browser.preview_engine.preview_window.is_none());
}

#[test]
fn stepping_to_the_next_image_keeps_the_preview_window() {
    let mut browser = browser_previewing_the_first_of_three(PreviewAutoClose::default());
    let window = browser.preview_engine.preview_window;

    let next = PreviewMessage::ImageStepRequested(ImageStep::Next);
    drop(browser.update(Message::Preview(next)));

    assert_eq!(browser.preview_engine.preview_window, window);
    let shown = browser.preview_engine.preview_shown_path.as_deref();
    assert_eq!(shown, Some(Path::new("/workspace/b.png")));
    assert_eq!(browser.tab().selected.as_deref(), shown);
}
