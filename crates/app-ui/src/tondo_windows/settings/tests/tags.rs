//! 设置的「标签」一页：就地改名、拖着换先后，索引关着时改不了文件上的。

use std::time::Instant;

use bennu_sidebar::TagList;
use file_core::{Tag, TagColor, TagName};
use tondo::{Application, Axis, InputEvent, ScrollDelta};

use super::{browser_with_settings, open, snapshot_of};
use crate::app::tags::{TagMessage, TagNamingTarget, TagSurface};
use crate::app::FileBrowser;
use crate::model::{Message, SettingsCategory};
use crate::tondo_windows::test_window::{executor, Opened};

/// 有 `names` 这几个标签（都是红的，都不是常用的），设置停在「标签」一页。
fn browser_with_tags(names: &[&str], indexing: bool) -> FileBrowser {
    let mut config = crate::config::default_user_config();
    config.search_index_enabled = indexing;
    config.tag_list = TagList::default();
    for name in names {
        config.tag_list.keep(Tag {
            name: TagName::parse(name).expect("是个名字"),
            color: TagColor::Red,
        });
    }
    let mut browser = browser_with_settings(config);
    browser.selected_settings_category = SettingsCategory::Tags;
    browser
}

/// 「标签」一页：点名字就地改，框一出来就能打字；主窗口还没回话时接着打的不丢；点了别处交给主窗口照办，框收了草稿也丢。
#[test]
fn a_tag_is_renamed_where_its_name_stands() {
    // 主窗口收到消息要把新的快照交给设置窗口。
    let _running = executor().enter();
    let mut browser = browser_with_tags(&["工作"], true);
    let mut window = open(&browser);
    let name = window.words("工作");
    window.click(name);
    let asked = window.sent();
    let [Message::Tags(started @ TagMessage::NamingStarted(TagSurface::Settings, target))] =
        asked.as_slice()
    else {
        panic!("{asked:?}");
    };
    drop(browser.update(Message::Tags(started.clone())));
    window.show(&browser);

    window.type_text("ab");
    let typed = window.sent();
    assert!(
        matches!(
            typed.as_slice(),
            [
                Message::Tags(TagMessage::NamingInputChanged(_)),
                Message::Tags(TagMessage::NamingInputChanged(both)),
            ] if both == "ab"
        ),
        "{typed:?}"
    );
    let elsewhere = window.words("Frequently used");
    window.click(elsewhere);
    let left = window.sent();
    assert!(
        matches!(left.as_slice(), [Message::Tags(TagMessage::NamingLeft(left))] if left == target),
        "{left:?}"
    );
}

/// 索引关着：找不到带着标签的文件，名字、颜色、删除都不给点，点说明去「索引」一页。
#[test]
fn without_the_index_tags_on_files_cannot_be_changed_here() {
    let mut window = open(&browser_with_tags(&["工作"], false));
    let name = window.words("工作");
    window.click(name);
    assert!(window.sent().is_empty());
    let why = "Turn on the search index to rename, recolor or delete tags on files.";
    let why = window.words(why);
    window.click(why);
    assert!(matches!(
        window.sent().as_slice(),
        [Message::SettingsCategorySelected(SettingsCategory::Index)]
    ));
}

/// 拖出自己上层的下级当场回到上层下面，和主窗口算的一样：主窗口的没变就不会再交快照来改正这一页。
#[test]
fn a_tag_dragged_away_from_the_one_above_it_goes_back_at_once() {
    let mut browser = browser_with_tags(&["工作", "工作/发票", "生活"], true);
    let mut window = open(&browser);
    let lines = ["工作", "工作/发票", "生活"].map(|name| window.words(name).1);
    // 名字后面空着的地方按住能拖。
    let blank = window.words("工作/发票").0 + 120.0;
    window.press((blank, lines[1]));
    for y in [lines[1] + 20.0, lines[2] + 10.0] {
        window.send(InputEvent::PointerMoved { x: blank, y });
    }
    window.release((blank, lines[2] + 10.0));

    let dragged = window.sent();
    let [Message::Tags(TagMessage::Arranged(shown))] = dragged.as_slice() else {
        panic!("{dragged:?}");
    };
    assert_eq!(*shown, browser.all_tags);
    let landed = ["工作", "工作/发票", "生活"].map(|name| window.words(name).1);
    assert_eq!(landed.map(f64::round), lines.map(f64::round));
    let _running = executor().enter();
    drop(browser.update(dragged[0].clone()));
    assert_eq!(*shown, browser.all_tags);
}

/// 只有优化构建的耗时有意义，所以平时不跑：
/// `cargo test --profile fast -p app-ui --bins the_page_keeps_up_with_many_tags -- --ignored --nocapture`。
#[test]
#[ignore = "只在优化构建里量"]
fn the_page_keeps_up_with_many_tags() {
    let _running = executor().enter();
    for count in [30, 300, 2000] {
        let names: Vec<String> = (0..count)
            .map(|index| format!("组{:03}/标签{index:04}", index / 10))
            .collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut browser = browser_with_tags(&names, true);
        let mut window = open(&browser);
        println!("{count} 个标签");

        let shown = snapshot_of(&browser);
        let at = Instant::now();
        assert!(snapshot_of(&browser) == shown);
        println!(
            "  主窗口每次更新多做的（取一份快照、比一比）：{:.2?}",
            at.elapsed()
        );

        let target = TagNamingTarget::New { under: None };
        let message = TagMessage::NamingStarted(TagSurface::Settings, target);
        drop(browser.update(Message::Tags(message)));
        window.show(&browser);
        let mut slowest = |name: &str, step: &mut dyn FnMut(&mut Opened)| {
            let at = Instant::now();
            step(&mut window);
            let handled = at.elapsed();
            let frames = (0..20).map(|_| {
                let at = Instant::now();
                window.frame();
                at.elapsed()
            });
            let frame = frames.max().expect("画了二十帧");
            println!("  {name}：处理 {handled:.2?}，最慢一帧 {frame:.2?}");
        };
        slowest("打一个字，主窗口还回来", &mut |window| {
            let typed = TagMessage::NamingInputChanged("a".to_owned());
            drop(browser.update(Message::Tags(typed)));
            window.hand_over(&browser);
        });
        slowest("滚动", &mut |window| {
            window.runtime.input(
                window.window,
                InputEvent::Scroll {
                    x: 600.0,
                    y: 500.0,
                    axis: Axis::Vertical,
                    delta: ScrollDelta::Steps(3.0),
                },
                &mut Default::default(),
            );
        });
        slowest("悬停换一行", &mut |window| {
            let moved = InputEvent::PointerMoved { x: 600.0, y: 560.0 };
            window
                .runtime
                .input(window.window, moved, &mut Default::default());
        });
    }
}
