use std::time::{Duration, Instant};

use bennu_theme::window_controls::{SidebarStyle, WindowControlKind};
use tondo::{Application, Canvas, Damage, FrameContext, InputEvent, PointerButton, Size};
use tondo_ui::{IconButton, Runtime, TextInput, MAIN_WINDOW};

use bennu_tondo::window_controls::APART;

use super::*;
use crate::model::BrowserViewMode;
use crate::shortcuts::ShortcutAction;
use crate::tondo_main::preview_window::tests::{shell, shell_with};
use crate::tondo_main::test_window::Window;

/// 地址栏占剩下的地方，不挤右边的：平时是一段段的路径，改字时是输入框，搜索框都还是那么宽、在它右边。
#[test]
fn the_address_bar_only_takes_the_room_the_others_leave() {
    let mut runtime = Runtime::new(shell());
    let size = Size {
        width: 1400,
        height: 700,
    };
    runtime.configure(MAIN_WINDOW, size, 1.0);
    let mut canvas = Canvas::new(size.width, size.height);
    let now = Instant::now();
    let mut fields = |runtime: &mut Runtime<MainShell>, at: u64| {
        let context = FrameContext {
            now: now + Duration::from_secs(at),
            previous_frame: Duration::ZERO,
        };
        runtime.paint(MAIN_WINDOW, context, &mut canvas, &mut Damage::default());
        runtime.bounds_of::<TextInput<MainShell>>(MAIN_WINDOW)
    };
    let shown = fields(&mut runtime, 0);
    let [search] = shown[..] else {
        panic!("平时只有搜索框一个输入框：{shown:?}");
    };
    assert_eq!(search.width, SEARCH_INPUT_WIDTH as i32);

    // 路径后面的空白处按一下就能改字。
    let (x, y) = (
        f64::from(search.x - 40),
        f64::from(search.y + search.height / 2),
    );
    let button = PointerButton::Primary;
    for event in [
        InputEvent::PointerMoved { x, y },
        InputEvent::PointerPressed { x, y, button },
        InputEvent::PointerReleased { x, y, button },
    ] {
        runtime.input(MAIN_WINDOW, event, &mut Default::default());
    }
    let editing = fields(&mut runtime, 1);
    let [address, beside] = editing[..] else {
        panic!("改字时多一个地址框：{editing:?}");
    };
    assert_eq!(beside, search, "搜索框没动");
    assert_eq!(
        address.right() + TOP_GAP as i32,
        search.x,
        "一直到搜索框边上：{address:?}"
    );
}

/// 侧栏顶上的按钮和内容区顶栏的在一条线上：嵌入的一样高，悬浮的往下让了一截、顶上那条也矮了一截。
#[test]
fn sidebar_and_toolbar_buttons_share_a_middle_line_in_both_sidebar_styles() {
    for style in SidebarStyle::ALL {
        let mut config = crate::config::default_user_config();
        config.sidebar_style = style;
        let mut runtime = Runtime::new(shell_with(config));
        let size = Size {
            width: 1400,
            height: 700,
        };
        runtime.configure(MAIN_WINDOW, size, 1.0);
        let mut canvas = Canvas::new(size.width, size.height);
        let context = FrameContext {
            now: Instant::now(),
            previous_frame: Duration::ZERO,
        };
        runtime.paint(MAIN_WINDOW, context, &mut canvas, &mut Damage::default());
        let middle = HEADER_HEIGHT as i32 / 2;
        let bar: Vec<_> = runtime
            .bounds_of::<IconButton<MainShell>>(MAIN_WINDOW)
            .into_iter()
            .filter(|button| button.y < middle)
            .collect();
        assert!(bar.len() > 3, "{style:?}：{bar:?}");
        assert!(
            bar.iter()
                .all(|button| button.y + button.height / 2 == middle),
            "{style:?}：{bar:?}"
        );
    }
}

/// 点在圆点上也是点设置按钮：它盖在按钮的角上。看过以后淡掉。
#[test]
fn the_dot_for_a_new_release_belongs_to_the_settings_button() {
    let mut config = crate::config::default_user_config();
    config.updates.last_check = Some(crate::config::UpdateLastCheck {
        at: std::time::SystemTime::now(),
        latest: semver::Version::new(99, 0, 0),
    });
    let mut shell = shell_with(config);
    shell.browser.selected_settings_category = crate::model::SettingsCategory::About;
    let mut window = Window::of(shell, BrowserViewMode::List, Vec::new());
    let tree = window.runtime.accessibility_tree(MAIN_WINDOW);
    let gear = tree
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some("Settings (version 99.0.0 is available)"))
        .and_then(|(_, node)| node.bounds())
        .expect("提示里说是哪一版");
    assert!(window.browser().unseen_release().is_some());

    let dot = (gear.x1 - 8.0, gear.y0 + 8.0);
    let color = |window: &Window| window.canvas.rgba_at(dot.0 as u32, dot.1 as u32);
    let shown = color(&window);
    window.press(dot, PointerButton::Primary);
    assert!(
        window.browser().unseen_release().is_none(),
        "设置开在「关于」上"
    );
    // 指针挪开，角上只剩侧栏的底。
    window.send(InputEvent::PointerMoved { x: 700.0, y: 500.0 });
    assert_ne!(color(&window), shown);
}

/// 窗口按钮自成一组：放在哪边，和旁边的按钮都比它们互相离得远。
#[test]
fn the_window_buttons_stand_apart_from_the_buttons_beside_them() {
    let gaps = |config| {
        let mut window = Window::of(shell_with(config), BrowserViewMode::List, Vec::new());
        let buttons = window
            .runtime
            .bounds_of::<IconButton<MainShell>>(MAIN_WINDOW);
        let named = |window: &mut Window, name: &str| {
            let tree = window.runtime.accessibility_tree(MAIN_WINDOW);
            let mut nodes = tree.nodes.iter().map(|(_, node)| node);
            let node = nodes.find(|node| node.label() == Some(name)).expect(name);
            node.bounds().expect("排过").x0.round() as i32
        };
        let minimize = named(&mut window, "Minimize");
        let close = named(&mut window, "Close");
        let row = buttons
            .iter()
            .find(|button| button.x == minimize)
            .unwrap()
            .y;
        let mut spots: Vec<_> = buttons
            .into_iter()
            .filter(|button| button.y == row)
            .collect();
        spots.sort_by_key(|button| button.x);
        let gap = |left: usize| spots[left + 1].x - spots[left].right();
        let first = spots
            .iter()
            .position(|button| button.x == minimize)
            .unwrap();
        let last = spots.iter().position(|button| button.x == close).unwrap();
        let outside = match first {
            0 => gap(last),
            first => gap(first - 1),
        };
        (gap(first), outside)
    };
    let mut on_the_left = crate::config::default_user_config();
    for kind in [
        WindowControlKind::Minimize,
        WindowControlKind::MaximizeRestore,
        WindowControlKind::Close,
    ] {
        let controls = &mut on_the_left.window_controls;
        controls.place(kind, WindowControlSide::Left, None);
    }
    for config in [crate::config::default_user_config(), on_the_left] {
        let (inside, outside) = gaps(config);
        assert!(
            outside >= inside + APART as i32,
            "里面 {inside}，外面 {outside}"
        );
    }
}

/// 「动画」关掉以后收侧栏一帧就到位；开着时要走好几帧。
#[test]
fn with_animations_switched_off_the_sidebar_folds_in_one_frame() {
    for animations in [true, false] {
        let mut window = Window::showing(BrowserViewMode::List, Vec::new());
        window.change(move |shell| {
            if !animations {
                drop(shell.browser.update(Message::AnimationsToggled));
            }
        });
        window.begin(|shell| drop(shell.browser.invoke_shortcut(ShortcutAction::ToggleSidebar)));
        window.frame();
        assert_eq!(window.runtime.wants_frame(MAIN_WINDOW), animations);
    }
}

/// 平铺的桌面把窗口挤得再窄，窗口按钮也都在窗口里，搜索框、「»」不压在上面。
#[test]
fn the_window_buttons_stay_clear_however_narrow_the_window_is() {
    use tondo::accesskit::Role;
    let mut window = Window::showing(BrowserViewMode::List, Vec::new());
    for sidebar in [crate::config::DEFAULT_SIDEBAR_WIDTH, 320.0] {
        window.change(move |shell| shell.browser.sidebar_width_when_shown = sidebar);
        for width in [640, 560, 420, 360, 340] {
            let size = Size { width, height: 400 };
            window.runtime.configure(MAIN_WINDOW, size, 1.0);
            window.canvas = Canvas::new(width, 400);
            window.settle();
            let tree = window.runtime.accessibility_tree(MAIN_WINDOW);
            let header = tree.nodes.iter().filter_map(|(_, node)| {
                let bounds = node.bounds()?;
                // 路径一段段的滚在地址栏里面，不算。
                let named = ["Settings", "More", "Minimize", "Maximize / Restore", "Close"];
                let counted = match node.role() {
                    Role::TextInput | Role::SearchInput => true,
                    _ => node.label().is_some_and(|label| named.contains(&label)),
                };
                let in_header = bounds.y1 <= f64::from(HEADER_HEIGHT) && bounds.x1 > bounds.x0;
                (counted && in_header)
                    .then(|| (bounds.x0, bounds.x1, node.label().map(str::to_owned)))
            });
            let mut header: Vec<_> = header.collect();
            header.sort_by(|one, other| one.0.total_cmp(&other.0));
            for pair in header.windows(2) {
                assert!(pair[0].1 <= pair[1].0, "{width}：{header:?}");
            }
            let last = header.last().expect("窗口按钮在");
            assert!(last.1 <= f64::from(width), "{width}：{header:?}");
            assert_eq!(last.2.as_deref(), Some("Close"), "{width}：{header:?}");
        }
    }
}
