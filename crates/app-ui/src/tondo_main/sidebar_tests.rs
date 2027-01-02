use tondo::{Application, Canvas, Damage, FrameContext, InputEvent, Key, PointerButton, Size};
use tondo_ui::{Runtime, MAIN_WINDOW};

use super::*;
use crate::model::{BrowserLocation, BrowserViewMode};
use crate::tondo_main::preview_window::tests::{shell, shell_with};
use crate::tondo_main::test_window::Window;

/// 收起时一台都不列；藏起来的那台只在 LocalSend 的右键菜单里，从那里放回来。
#[test]
fn devices_under_local_send_fold_away_and_come_back_after_being_hidden() {
    let mut shell = shell();
    let mut config = crate::config::default_user_config();
    let favorite = |name: &str| crate::config::FavoriteTransferDevice {
        fingerprint: name.to_owned(),
        alias: name.to_owned(),
        custom_alias: false,
        address: None,
        device_type: None,
        added_at: String::new(),
        hidden_in_sidebar: false,
    };
    config.transfer_favorite_devices = vec![favorite("PHONE"), favorite("TABLET")];
    shell.browser = FileBrowser::new(config).0;
    let below = |shell: &MainShell| local_send(shell).len() - 1;
    let fold = || Message::Transfer(TransferMessage::SidebarDevicesFoldToggled);
    let toggle = || Message::Transfer(TransferMessage::SidebarDeviceToggled("PHONE".into()));
    assert_eq!(below(&shell), 2);
    for (message, listed) in [(fold(), 0), (fold(), 2), (toggle(), 1), (toggle(), 2)] {
        shell.dispatch(message);
        assert_eq!(below(&shell), listed);
        // 头一行是「在侧栏显示」。
        assert_eq!(local_send_menu(&shell).len(), 1 + 2);
    }
}

/// 在主窗口里把第二个智能文件夹拖到第一个上面：存下的先后跟着换。中间有没画的组（标签），也不会认错是哪一组。
#[test]
fn dragging_a_smart_folder_up_changes_the_saved_order() {
    let mut shell = shell();
    let mut config = crate::config::default_user_config();
    config.smart_folders = vec!["甲".to_owned(), "乙".to_owned()];
    shell.browser = FileBrowser::new(config).0;
    let mut runtime = Runtime::new(shell);
    let size = Size {
        width: 1000,
        height: 1400,
    };
    runtime.configure(MAIN_WINDOW, size, 1.0);
    let mut canvas = Canvas::new(size.width, size.height);
    let mut now = std::time::Instant::now();
    let mut frame = |runtime: &mut Runtime<MainShell>| {
        let context = FrameContext {
            now,
            previous_frame: std::time::Duration::ZERO,
        };
        runtime.paint(MAIN_WINDOW, context, &mut canvas, &mut Damage::default());
        now += std::time::Duration::from_millis(16);
    };
    frame(&mut runtime);
    // 收藏空着，不画。
    let places = runtime.app().browser.sidebar_locations.len() as f64 + 2.0;
    let side = runtime.bounds_of::<Nav<MainShell, Option<Place>>>(MAIN_WINDOW)[0];
    use tondo_ui::nav_sizes::{CAPTION_HEIGHT, GROUP_GAP, ROW_GAP, ROW_HEIGHT, TOP};
    let step = f64::from(ROW_HEIGHT + ROW_GAP);
    let first = TOP + GROUP_GAP + CAPTION_HEIGHT + ROW_HEIGHT / 2.0;
    let first = f64::from(side.y) + places * step + f64::from(first);
    let (x, second) = (f64::from(side.x) + 60.0, first + step);
    let mut send = |runtime: &mut Runtime<MainShell>, event| {
        runtime.input(MAIN_WINDOW, event, &mut Default::default());
        frame(runtime);
    };
    let button = PointerButton::Primary;
    send(&mut runtime, InputEvent::PointerMoved { x, y: second });
    send(
        &mut runtime,
        InputEvent::PointerPressed {
            x,
            y: second,
            button,
        },
    );
    for y in [second - 20.0, first - 5.0] {
        send(&mut runtime, InputEvent::PointerMoved { x, y });
    }
    let y = first - 5.0;
    send(&mut runtime, InputEvent::PointerReleased { x, y, button });
    let saved = &runtime.app().browser.user_config().smart_folders;
    assert_eq!(*saved, ["乙", "甲"]);
}

/// 收藏的文件夹选了主题里的图标：侧栏画它，这时才去读系统的图标主题。
#[test]
fn a_favorite_with_its_own_icon_is_drawn_from_the_icon_theme() {
    let mut shell = shell();
    let games = PathBuf::from("/files/games");
    shell.browser.sidebar_locations = vec![bennu_sidebar::SidebarLocation {
        label: "games".to_owned(),
        path: games.clone(),
        kind: bennu_sidebar::SidebarLocationKind::Bookmark,
    }];
    let mut runtime = Runtime::new(shell);
    let size = Size {
        width: 1000,
        height: 900,
    };
    runtime.configure(MAIN_WINDOW, size, 1.0);
    let mut canvas = Canvas::new(size.width, size.height);
    let mut draw = |runtime: &mut Runtime<MainShell>| {
        let context = FrameContext {
            now: std::time::Instant::now(),
            previous_frame: std::time::Duration::ZERO,
        };
        runtime.paint(MAIN_WINDOW, context, &mut canvas, &mut Damage::default());
        runtime.woken();
    };
    draw(&mut runtime);
    assert!(runtime.app().browser.icon_theme_in_use().is_none());

    let style = file_core::FolderStyle {
        icon: Some(file_core::ChosenIcon::Themed("folder-games".into())),
        ..file_core::FolderStyle::default()
    };
    let handle = runtime.app().handle.clone().expect("窗口开着就有句柄");
    handle.update(move |shell: &mut MainShell| {
        shell.dispatch(Message::FolderStylesRead(vec![(games, style)]));
        let theme = desktop_linux::IconTheme::load(None);
        shell.dispatch(Message::SystemIconThemeChanged(theme.into()));
    });
    runtime.woken();
    draw(&mut runtime);
    assert!(runtime.app().browser.icon_theme_in_use().is_some());
}

/// 在文件夹里就能清空回收站：右键侧栏那一项，不用先进去；真删之前先问，空着就说一声。在设置里把「清空回收站」从
/// 菜单拿掉了，这里也没有。
#[test]
fn the_trash_is_emptied_from_the_sidebar_without_going_there() {
    for offered in [true, false] {
        let mut config = crate::config::default_user_config();
        for entry in &mut config.context_menus.trash.entries {
            entry.visible = offered || entry.item != TrashMenuItem::EmptyTrash;
        }
        let mut window = Window::of(shell_with(config), BrowserViewMode::List, Vec::new());
        let tree = window.runtime.accessibility_tree(MAIN_WINDOW);
        let name = tr!("Trash");
        let row = (tree.nodes.iter())
            .find(|(_, node)| node.label() == Some(name.as_str()))
            .and_then(|(_, node)| node.bounds())
            .expect("侧栏里有回收站");
        let middle = ((row.x0 + row.x1) / 2.0, (row.y0 + row.y1) / 2.0);
        window.press(middle, PointerButton::Secondary);
        assert_eq!(window.menu_is_open(), offered);
        if !offered {
            continue;
        }
        window.key(Key::Down);
        window.key(Key::Enter);
        window.work_until(|browser| browser.modal().is_some() || browser.current_error().is_some());
        assert!(window.browser().operation_queue.tasks().is_empty());
        let location = &window.browser().tab().location;
        assert!(!matches!(location, BrowserLocation::Trash));
    }
}
