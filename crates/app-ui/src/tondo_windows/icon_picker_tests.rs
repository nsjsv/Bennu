use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

use desktop_linux::{IconContext, IconTheme};
use tondo::accesskit::Role;
use tondo::{Application, Axis, Key, Modifiers, ScrollDelta};

use super::*;
use crate::app::icon_picker::IconUse;
use crate::app::FileBrowser;
use crate::model::{FilePropertiesRequest, FilePropertiesState, FilePropertiesTargetSet};
use crate::tondo_windows::test_window::{executor, Opened};
use crate::tondo_windows::WindowsSnapshot;

fn themed(name: &str) -> ChosenIcon {
    ChosenIcon::Themed(name.into())
}

/// 「选择图标」开着，列着 `icons`。
fn picking(theme: &Arc<IconTheme>, icons: HashMap<String, IconContext>) -> FileBrowser {
    let _runtime = executor().enter();
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    let request = FilePropertiesRequest {
        targets: FilePropertiesTargetSet::single(PathBuf::from("/files/games")),
        generation: 1,
    };
    let state = FilePropertiesState::loading(request, Default::default());
    browser.properties = Some(state);
    drop(browser.update(Message::IconPickerRequested(IconUse::Folder)));
    drop(browser.update(Message::SystemIconThemeChanged(Arc::clone(theme))));
    let catalog = Arc::new(IconCatalog::new(Vec::new(), icons));
    let listed = IconPickerMessage::Listed(Arc::clone(theme), Ok(catalog));
    drop(browser.update(send(listed)));
    browser
}

fn few() -> FileBrowser {
    let icons = [
        ("folder-music", IconContext::Places),
        ("folder-games", IconContext::Places),
        ("camp", IconContext::Applications),
    ];
    let icons = icons.map(|(name, context)| (name.to_owned(), context));
    picking(&Arc::new(IconTheme::load(None)), icons.into())
}

fn open(browser: &FileBrowser) -> Opened {
    let snapshot = WindowsSnapshot::of(browser).expect("窗口开着");
    Opened::of(snapshot, SideWindow::IconPicker, DEFAULT_SIZE)
}

/// 窗口里送回来的交给主窗口，再把新的快照交回去。
fn exchange(window: &mut Opened, browser: &mut FileBrowser) -> Vec<Message> {
    let sent = window.sent();
    for message in &sent {
        drop(browser.update(message.clone()));
    }
    if browser.properties.is_some() {
        window.show(browser);
    }
    sent
}

fn picked(sent: &[Message]) -> Option<&ChosenIcon> {
    sent.iter().find_map(|message| match message {
        Message::IconPicker(IconPickerMessage::Chosen(icon)) => Some(icon),
        _ => None,
    })
}

/// 点一下只是选中，「选择」才用它；没选时「选择」按不了。
#[test]
fn one_click_selects_and_the_button_uses_it() {
    let mut browser = few();
    let mut window = open(&browser);
    let button = window.words(&tr!("Select"));
    window.click(button);
    assert_eq!(picked(&exchange(&mut window, &mut browser)), None);

    let camp = window.words("camp");
    window.click(camp);
    assert_eq!(picked(&exchange(&mut window, &mut browser)), None);
    window.click(button);
    assert_eq!(
        picked(&exchange(&mut window, &mut browser)),
        Some(&themed("camp"))
    );
}

#[test]
fn a_double_click_uses_the_icon_at_once() {
    let mut browser = few();
    let mut window = open(&browser);
    let games = window.words("folder-games");
    window.click(games);
    window.click(games);
    assert_eq!(
        picked(&exchange(&mut window, &mut browser)),
        Some(&themed("folder-games"))
    );
}

/// 一开就能打字；搜不到时说一声；筛掉了选中的，回车也不会用看不见的那个。
#[test]
fn typing_right_away_searches_and_enter_never_uses_a_hidden_icon() {
    let mut browser = few();
    drop(browser.update(send(IconPickerMessage::Selected(Some(themed("camp"))))));
    let mut not_yet = WindowsSnapshot::of(&browser).expect("属性窗口开着");
    not_yet.contents.icon_picker = None;
    let mut window = Opened::of(not_yet, SideWindow::Properties, DEFAULT_SIZE);
    window.hand_over(&browser);
    window.runtime.windows();
    window.window = SideWindow::IconPicker.id();
    window.resize(DEFAULT_SIZE, 1.0);

    window.type_text("music");
    exchange(&mut window, &mut browser);
    assert!(window.find("folder-music").is_some());
    assert!(window.find("camp").is_none());

    window.key(Key::Enter, None, Modifiers::default());
    assert_eq!(picked(&exchange(&mut window, &mut browser)), None);

    window.type_text("zzz");
    exchange(&mut window, &mut browser);
    assert!(window.find(&tr!("No icons found")).is_some());
}

/// 从启动器、工具栏里打开时没有别的旁边窗口，它是头一个：照样一开就能打字搜。
#[test]
fn typing_right_away_searches_when_no_other_window_was_open() {
    let mut browser = few();
    let mut window = open(&browser);
    window.type_text("music");
    exchange(&mut window, &mut browser);
    assert!(window.find("folder-music").is_some());
    assert!(window.find("camp").is_none());
}

/// 最小的窗口里几样都放得下，谁也不压着谁。
#[test]
fn everything_fits_in_the_smallest_window() {
    let browser = few();
    let mut window = open(&browser);
    window.resize(MIN_SIZE, 1.0);
    let (width, height) = (f64::from(MIN_SIZE.0), f64::from(MIN_SIZE.1));
    let search = window.spots(Role::TextInput)[0];
    let first = window.words("folder-games");
    let buttons = [tr!("Browse Pictures..."), tr!("Cancel"), tr!("Select")];
    let buttons = buttons.map(|words| window.words(&words));
    for (x, y) in buttons {
        assert!(x < width && y < height, "({x}, {y})");
        assert!(search.1 < first.1 && first.1 < y);
    }
    assert!(buttons[0].0 < buttons[1].0 && buttons[1].0 < buttons[2].0);
}

/// 几千个图标：开窗口、搜索、滚动，每次更新、每一帧多久。只有优化构建的耗时有意义，所以平时不跑：
/// `cargo test --profile fast -p app-ui thousands_of_icons -- --ignored --nocapture`，
/// `ICON_THEME` 给一个装着的主题。解码程序要和测试程序放在一起。
#[test]
#[ignore = "只在优化构建里量"]
fn thousands_of_icons_open_search_and_scroll_within_a_frame() {
    let theme = std::env::var("ICON_THEME").expect("ICON_THEME 给一个装着的主题");
    let theme = Arc::new(IconTheme::load(Some(&theme)));
    let at = Instant::now();
    let icons = theme.icons();
    println!(
        "主题 {:?}：{} 个图标，读名字 {:.2?}",
        theme.name(),
        icons.len(),
        at.elapsed()
    );
    let mut browser = picking(&theme, icons);
    let mut window = open(&browser);

    let mut slowest = std::time::Duration::ZERO;
    for query in ["f", "fo", "fol", "folder", "folder m", "", "e", ""] {
        let at = Instant::now();
        drop(browser.update(send(IconPickerMessage::QueryChanged(query.to_owned()))));
        let updated = at.elapsed();
        window.hand_over(&browser);
        let at = Instant::now();
        window.frame();
        println!(
            "搜「{query}」：主窗口 {updated:.2?}，画 {:.2?}",
            at.elapsed()
        );
        slowest = slowest.max(updated).max(at.elapsed());
        window.settle();
    }
    let (x, y) = window.words("folder");
    let mut frames = Vec::new();
    for step in 0..600 {
        if step % 6 == 0 {
            window.scroll((x, y), ScrollDelta::Steps(3.0), Axis::Vertical);
        }
        let at = Instant::now();
        window.runtime.woken();
        window.frame();
        frames.push(at.elapsed());
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    frames.sort();
    println!(
        "滚动：中间 {:.2?}，百里挑一 {:.2?}，最慢 {:.2?}；搜索最慢 {slowest:.2?}",
        frames[frames.len() / 2],
        frames[frames.len() * 99 / 100],
        frames[frames.len() - 1],
    );
}
