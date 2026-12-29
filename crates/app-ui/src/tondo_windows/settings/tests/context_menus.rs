//! 设置的「右键菜单」一页：往上拖成横按钮，在那一排里换先后、拖出去拿掉，图钉，组在行下面展开。

use std::time::{Duration, Instant};

use tondo::accesskit::Role;
use tondo::{Application, InputEvent, Key, Modifiers, WindowRequests};
use tondo_ui::PullGrid;

use super::{browser_on, open_at, snapshot_of, WIDTH};
use crate::app::FileBrowser;
use crate::model::{
    ContextMenuSettingsPage, FileAreaMenuItem, MenuButtons, Message, SettingsCategory,
};
use crate::tondo_windows::app::WindowsApp;
use crate::tondo_windows::test_window::{executor, Opened};

/// 停在「右键菜单」一页的设置窗口，高得一页全看得见。
fn opened() -> (FileBrowser, Opened) {
    let browser = browser_on(SettingsCategory::ContextMenu);
    let window = open_at(snapshot_of(&browser), (WIDTH, 1400));
    (browser, window)
}

/// 从 `from` 按下，挪到 `to`，还没松手。
fn drag(window: &mut Opened, from: (f64, f64), to: (f64, f64)) {
    window.press(from);
    for step in 1..=4 {
        let part = f64::from(step) / 4.0;
        window.send(InputEvent::PointerMoved {
            x: from.0 + (to.0 - from.0) * part,
            y: from.1 + (to.1 - from.1) * part,
        });
    }
}

/// 发给主窗口的只有一条、是改横按钮的：照办，把新的快照交回来，横按钮现在是这几个。
fn buttons_sent(browser: &mut FileBrowser, window: &mut Opened) -> Vec<FileAreaMenuItem> {
    let mut sent = window.sent();
    let [Message::ContextMenuButtonsChanged { page, buttons }] = sent.as_slice() else {
        panic!("{sent:?}");
    };
    assert_eq!(*page, ContextMenuSettingsPage::FileEntry);
    let items = buttons.items().to_vec();
    let _ = browser.update(sent.remove(0));
    window.show(browser);
    items
}

#[test]
fn an_item_dragged_to_the_top_becomes_a_button_and_a_button_dragged_out_goes_away() {
    use FileAreaMenuItem::{Copy, Move, Open, Paste, Rename};
    // 主窗口收到消息要把新的快照交给设置窗口。
    let _running = executor().enter();
    let (mut browser, mut window) = opened();
    let strip = ["Move", "Copy", "Paste", "Rename"].map(|name| window.words(name));

    // 经过时那一排就排成松手以后的样子；离开又变回来，在别处松手什么也不改。
    let open = window.words("Open");
    drag(&mut window, open, strip[1]);
    assert_eq!(window.words("Open").0.round(), strip[1].0.round());
    window.send(InputEvent::PointerMoved {
        x: strip[1].0,
        y: strip[1].1 - 80.0,
    });
    assert_eq!(window.words("Copy"), strip[1]);
    window.release((strip[1].0, strip[1].1 - 80.0));
    assert!(window.sent().is_empty());

    // 插在松手那一格，不换掉谁；第五个折到第二行。
    drag(&mut window, open, strip[1]);
    window.release(strip[1]);
    let landed = buttons_sent(&mut browser, &mut window);
    assert_eq!(landed, [Move, Open, Copy, Paste, Rename]);
    let second_line = window.words("Rename");
    assert_eq!(second_line.0.round(), strip[0].0.round());
    assert!(second_line.1 > strip[0].1 + 40.0);

    // 在里面拖是换先后，能换到另一行；拖出去是拿掉。
    drag(&mut window, strip[1], second_line);
    window.release(second_line);
    let landed = buttons_sent(&mut browser, &mut window);
    assert_eq!(landed, [Move, Copy, Paste, Rename, Open]);
    let out = (strip[0].0, strip[0].1 + 300.0);
    drag(&mut window, strip[0], out);
    window.release(out);
    let landed = buttons_sent(&mut browser, &mut window);
    assert_eq!(landed, [Copy, Paste, Rename, Open]);
    assert_eq!(window.words("Open").0.round(), strip[3].0.round());
}

/// 拖到一半这一页没了（按 Esc 关了窗口、换了一页）：再回来时那一排是原来的样子，接着拖别的，放上去的就是别的。
#[test]
fn a_drag_cut_short_by_leaving_the_page_is_forgotten() {
    use FileAreaMenuItem::{Copy, Delete, Move, Paste, Rename};
    let _running = executor().enter();
    let (mut browser, mut window) = opened();
    let top = window.words("Copy");
    let (open, delete) = (window.words("Open"), window.words("Delete"));
    drag(&mut window, open, top);
    for category in [SettingsCategory::General, SettingsCategory::ContextMenu] {
        browser.selected_settings_category = category;
        // 旧的一页还在淡出，指针还按着在动。
        window.hand_over(&browser);
        window.send(InputEvent::PointerMoved {
            x: top.0 + 4.0,
            y: top.1,
        });
        window.release(top);
    }
    assert_eq!(window.words("Copy"), top);
    drag(&mut window, delete, top);
    window.release(top);
    let landed = buttons_sent(&mut browser, &mut window);
    assert_eq!(landed, [Move, Delete, Copy, Paste, Rename]);
}

/// 拖着时按 Esc 只是放回去，窗口还开着；没在拖时才交给主窗口（它来关）。
#[test]
fn escape_puts_a_dragged_item_back_before_it_closes_the_window() {
    let (_, mut window) = opened();
    let (open, top) = (window.words("Open"), window.words("Copy"));
    drag(&mut window, open, top);
    assert_ne!(window.words("Copy"), top);
    window.key(Key::Escape, None, Modifiers::default());
    assert_eq!(window.words("Copy"), top);
    window.release(top);
    assert!(window.sent().is_empty());
    window.key(Key::Escape, None, Modifiers::default());
    let sent = window.sent();
    assert!(
        matches!(sent.as_slice(), [Message::SideWindowKey(..)]),
        "{sent:?}"
    );
}

/// 不写名字时那几个挨着排在左边，拖上去也照那几格算；拖到右边空着的地方放最后一格。
#[test]
fn an_item_dragged_onto_the_compact_row_lands_in_the_cell_under_the_pointer() {
    use FileAreaMenuItem::{Copy, Move, Open, Paste, Rename};
    let _running = executor().enter();
    let (mut browser, mut window) = opened();
    let _ = browser.update(Message::ContextMenuButtonNamesToggled(false));
    window.show(&browser);
    let grids = window
        .runtime
        .bounds_of::<PullGrid<WindowsApp>>(window.window);
    let row = grids[0];
    assert_eq!((row.width, row.height), (8 * 34, 34));
    let middle = f64::from(row.y) + 17.0;
    let cell = |index: f64| (f64::from(row.x) + 34.0 * index + 17.0, middle);

    let open = window.words("Open");
    drag(&mut window, open, cell(2.0));
    window.release(cell(2.0));
    let landed = buttons_sent(&mut browser, &mut window);
    assert_eq!(landed, [Move, Copy, Open, Paste, Rename]);
    let blank = (f64::from(row.right()) + 20.0, middle);
    drag(&mut window, cell(0.0), blank);
    window.release(blank);
    let landed = buttons_sent(&mut browser, &mut window);
    assert_eq!(landed, [Copy, Open, Paste, Rename, Move]);
}

/// 图钉做的和拖一样：点一下放到最后，再点拿掉。
#[test]
fn the_pin_puts_an_item_on_top_and_takes_it_off() {
    // 主窗口收到消息要把新的快照交给设置窗口。
    let _running = executor().enter();
    let (mut browser, mut window) = opened();
    // 「打开」是第一行（按钮里也有同名的，按第四行往上数）；每行最右边是眼睛，它左边是图钉。按钮多了一行，下面的行会往下挪，
    // 每次都重新找。
    let pin = |window: &mut Opened| {
        let row = window.words("Smart Extract Here").1 - 3.0 * 38.0;
        let spots = window.spots(Role::Button).into_iter();
        let mut spots: Vec<_> = spots.filter(|spot| (spot.1 - row).abs() < 12.0).collect();
        spots.swap_remove(spots.len() - 2)
    };
    let four = MenuButtons::for_entries();
    let at = pin(&mut window);
    window.click(at);
    let landed = buttons_sent(&mut browser, &mut window);
    assert_eq!(landed, four.with(FileAreaMenuItem::Open, 4).items());
    let at = pin(&mut window);
    window.click(at);
    let landed = buttons_sent(&mut browser, &mut window);
    assert_eq!(landed, four.items());
}

/// 组点开了成员就在那一行下面，能换先后，也能往上拖成按钮。
#[test]
fn the_members_of_a_group_unfold_below_it_and_can_be_dragged() {
    // 主窗口收到消息要把新的快照交给设置窗口。
    let _running = executor().enter();
    let (mut browser, mut window) = opened();
    let strip = window.words("Rename");
    let anchor = FileAreaMenuItem::NewEntry;
    let _ = browser.update(Message::ContextMenuPreviewExpansionChanged(Some(anchor)));
    window.show(&browser);
    let (group, file) = (window.words("New..."), window.words("New File"));
    let folder = window.words("New Folder");
    assert!(group.1 < file.1 && file.1 < folder.1);

    let preferences = &browser.user_config().context_menus;
    let members = preferences.settings_member_rows(ContextMenuSettingsPage::FileEntry, anchor);
    drag(&mut window, file, (file.0, folder.1 + 6.0));
    window.release((file.0, folder.1 + 6.0));
    let mut sent = window.sent();
    assert!(
        matches!(
            sent.as_slice(),
            [Message::ContextMenuSettingsItemMoved { from, to, .. }]
                if (*from, *to) == (members[0].entry_index, members[1].entry_index)
        ),
        "{sent:?}"
    );
    let _ = browser.update(sent.remove(0));
    window.show(&browser);
    assert_eq!(window.words("New Folder").1, file.1);

    drag(&mut window, file, strip);
    window.release(strip);
    let landed = buttons_sent(&mut browser, &mut window);
    assert_eq!(
        landed[3..],
        [FileAreaMenuItem::NewFolder, FileAreaMenuItem::Rename]
    );
}

/// 名字关掉了，那一排只剩图标；没有这一排的菜单也没有这个开关。
#[test]
fn names_under_the_buttons_can_be_turned_off() {
    // 主窗口收到消息要把新的快照交给设置窗口。
    let _running = executor().enter();
    let (mut browser, mut window) = opened();
    assert!(window.find("Paste").is_some());
    let _ = browser.update(Message::ContextMenuButtonNamesToggled(false));
    window.show(&browser);
    let strip_bottom = window.words("Open").1;
    assert!(window.words("Paste").1 > strip_bottom, "只剩下面那一行");

    let page = ContextMenuSettingsPage::Trash;
    let _ = browser.update(Message::ContextMenuSettingsPageSelected(page));
    window.show(&browser);
    assert_eq!(window.find("Show names under the buttons"), None);
}

/// 往上拖着一项在那一排上来回走，每挪一下整页重排一次。缩放 2。只有优化构建的耗时有意义，所以平时不跑：
/// `cargo test --profile fast -p app-ui --bins dragging_an_item_to_the_top_fits_in_a_frame -- --ignored --nocapture`。
#[test]
#[ignore = "只在优化构建里量"]
fn dragging_an_item_to_the_top_fits_in_a_frame() {
    let (_browser, mut window) = opened();
    window.resize((WIDTH, 1400), 2.0);
    let (open, first, last) = (
        window.words("Open"),
        window.words("Move"),
        window.words("Rename"),
    );
    drag(&mut window, open, first);
    let mut taken: Vec<Duration> = (0..240)
        .map(|step| {
            let part = f64::from(step % 60) / 60.0;
            let moved = InputEvent::PointerMoved {
                x: first.0 + (last.0 - first.0) * part,
                y: first.1,
            };
            let at = Instant::now();
            window
                .runtime
                .input(window.window, moved, &mut WindowRequests::default());
            window.frame();
            at.elapsed()
        })
        .collect();
    taken.sort();
    println!("一帧：中间 {:.2?}，最慢 {:.2?}", taken[120], taken[239]);
}
