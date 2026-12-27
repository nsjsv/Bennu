//! 标签多了以后各处还跟不跟得上：侧栏、右键菜单、浮窗、标签列，三十个标签和两千个标签比。

use std::time::{Duration, Instant};

use bennu_sidebar::SidebarSection;
use file_core::{
    tag_key, DirectoryEntry, EntryMetadata, FileKind, Tag, TagBranch, TagColor, TagName,
};
use file_search::{KnownTags, TagBranchFiles, TagFilter};
use tondo::{Axis, InputEvent, Key, KeyInput, Modifiers, PointerButton, ScrollDelta};
use tondo_ui::{List, MAIN_WINDOW};

use super::test_window::Window;
use super::MainShell;
use crate::app::tags::{TagEditorMessage, TagMessage};
use crate::model::{BrowserViewMode, DirectoryEntrySnapshot, ListColumnKind, Message};

const ROUNDS: usize = 7;
const FILES: usize = 20_000;

fn tag(index: usize) -> Tag {
    Tag {
        name: TagName::parse(&format!("组{:03}/标签{index:04}", index / 10)).expect("是个名字"),
        color: TagColor::ALL[index % TagColor::ALL.len()],
    }
}

/// 索引里有 `count` 个标签，每十个一组，每一支 `files` 个文件。
fn known(count: usize, files: u64) -> KnownTags {
    let tags: Vec<Tag> = (0..count).map(tag).collect();
    let mut scopes: Vec<String> = tags.iter().map(|tag| tag.name.key()).collect();
    scopes.extend((0..count.div_ceil(10)).map(group));
    scopes.sort();
    let branches = scopes.into_iter().map(|scope| TagBranchFiles {
        scope,
        files,
        colors: vec![(TagColor::Red, files)],
    });
    KnownTags {
        tags,
        branches: branches.collect(),
    }
}

fn group(index: usize) -> String {
    tag_key(&format!("组{index:03}"))
}

/// 开着标签列的列表，每个文件四个标签；侧栏里各组都展开着。
fn window(count: usize) -> Window {
    let entries = (0..FILES)
        .map(|index| {
            let path = format!("/files/file-{index:06}.txt").into();
            let tags = (0..4).map(|each| tag((index * 7 + each) % count));
            DirectoryEntry::new(path, FileKind::File, EntryMetadata::default(), false)
                .with_tags(tags.collect())
                .with_discovery_index(index)
        })
        .collect::<DirectoryEntrySnapshot>();
    let mut window = Window::showing(BrowserViewMode::List, entries);
    window.run(Message::ListColumnVisibilityToggled(ListColumnKind::Tags));
    window.run(told(count, 1));
    window.change(move |shell| {
        let tree = &mut shell.browser.tag_tree;
        for index in 0..count.div_ceil(10) {
            tree.unfold(group(index));
        }
    });
    window.run(told(count, 2));
    window
}

fn told(count: usize, files: u64) -> Message {
    Message::Tags(TagMessage::KnownTagsChanged(known(count, files)))
}

fn say(window: &mut Window, message: Message) {
    window.begin(|shell| shell.dispatch(message));
}

/// 收这一下、画下一帧各多久，取中间那次；接着的动画里最慢的一帧。
fn timed(
    window: &mut Window,
    mut prepare: impl FnMut(&mut Window),
    mut step: impl FnMut(&mut Window, usize),
) -> [Duration; 3] {
    let mut taken = [const { Vec::new() }; 3];
    for round in 0..ROUNDS {
        prepare(window);
        window.settle();
        let at = Instant::now();
        step(window, round);
        taken[0].push(at.elapsed());
        let at = Instant::now();
        window.frame();
        taken[1].push(at.elapsed());
        let frames = (0..20).map(|_| {
            let at = Instant::now();
            window.frame();
            at.elapsed()
        });
        taken[2].push(frames.max().expect("画了二十帧"));
    }
    taken.map(|mut taken| {
        taken.sort();
        taken[ROUNDS / 2]
    })
}

fn middle(area: tondo::Rect) -> (f64, f64) {
    (
        f64::from(area.x + area.width / 2),
        f64::from(area.y + area.height / 2),
    )
}

fn scrolled((x, y): (f64, f64), round: usize) -> InputEvent {
    let steps = if round % 2 == 0 { 3.0 } else { -3.0 };
    InputEvent::Scroll {
        x,
        y,
        axis: Axis::Vertical,
        delta: ScrollDelta::Steps(steps),
    }
}

/// 只有优化构建的耗时有意义，所以平时不跑：
/// `cargo test --profile fast -p app-ui --bins many_tags_fit_in_a_frame -- --ignored --nocapture`。
#[test]
#[ignore = "只在优化构建里量"]
fn many_tags_fit_in_a_frame() {
    for count in [30, 300, 2000] {
        println!("{count} 个标签");
        let report = |name: &str, [handled, drawn, moving]: [Duration; 3]| {
            println!("  {name}：处理 {handled:.2?}，画 {drawn:.2?}，动画里最慢 {moving:.2?}");
        };
        let mut window = window(count);
        // 侧栏在最左边，靠下是标签。
        let side = (100.0, 700.0);
        let files = middle(window.runtime.bounds_of::<List<MainShell>>(MAIN_WINDOW)[0]);
        let nothing = |_: &mut Window| {};

        report(
            "索引推来新的个数",
            timed(&mut window, nothing, |window, round| {
                say(window, told(count, 10 + round as u64));
            }),
        );
        report(
            "滚侧栏",
            timed(&mut window, nothing, |window, round| {
                window.input(scrolled(side, round));
            }),
        );
        report(
            "滚标签列",
            timed(&mut window, nothing, |window, round| {
                window.input(scrolled(files, round));
            }),
        );
        let fold = |window: &mut Window, _| {
            let folded = TagMessage::FoldToggled(group(1));
            say(window, Message::Tags(folded));
        };
        report("展开收起一支", timed(&mut window, nothing, fold));
        // 有下层的行上箭头淡出来。
        let ((x, y), out) = (side, files);
        report(
            "停到侧栏一行上",
            timed(
                &mut window,
                |window| window.input(InputEvent::PointerMoved { x: out.0, y: out.1 }),
                |window, round| {
                    let y = y - 34.0 * round as f64;
                    window.input(InputEvent::PointerMoved { x, y });
                },
            ),
        );
        let section = |window: &mut Window, _| {
            say(
                window,
                Message::SidebarSectionFoldToggled(SidebarSection::Tags),
            );
        };
        report("收起展开整组标签", timed(&mut window, nothing, section));
        if window
            .browser()
            .user_config()
            .sidebar_folded
            .contains(SidebarSection::Tags)
        {
            section(&mut window, 0);
        }
        report(
            "右键",
            timed(
                &mut window,
                |window| {
                    if window.menu_is_open() {
                        window.key(Key::Escape);
                    }
                },
                |window, _| {
                    let ((x, y), button) = (files, PointerButton::Secondary);
                    window.input(InputEvent::PointerMoved { x, y });
                    window.input(InputEvent::PointerPressed { x, y, button });
                    window.input(InputEvent::PointerReleased { x, y, button });
                },
            ),
        );
        window.key(Key::Escape);

        let open = |window: &mut Window| {
            let targets = [std::path::PathBuf::from("/files/file-000001.txt")].into();
            say(window, Message::Tags(TagMessage::EditorRequested(targets)));
        };
        report(
            "打开浮窗",
            timed(
                &mut window,
                |window| window.run(Message::DismissFloating),
                |window, _| open(window),
            ),
        );
        report(
            "浮窗里打字",
            timed(
                &mut window,
                |window| {
                    let empty = TagEditorMessage::InputChanged(String::new());
                    window.run(Message::Tags(TagMessage::Editor(empty)));
                },
                |window, _| {
                    window.input(InputEvent::Key(KeyInput {
                        key: Key::Other,
                        text: Some("标".to_owned()),
                        modifiers: Modifiers::default(),
                    }));
                },
            ),
        );
        window.run(Message::DismissFloating);

        let branch = |index: usize| TagBranch {
            name: tag(index).name,
            color: None,
        };
        let above = tag(count - 1).name.above();
        let at = Instant::now();
        assert!(window
            .browser()
            .tag_can_go_under(&branch(0), above.as_ref()));
        println!("  拖着标签问一次能不能放：{:.2?}", at.elapsed());

        // 侧栏和旁边那一列都列着全部，各支都展开。
        let picked = |index: usize| TagFilter {
            name: tag(index).name.as_str().to_owned(),
            color: None,
        };
        report(
            "打开所有标签",
            timed(
                &mut window,
                |window| {
                    let one = TagMessage::SidebarTagOpened(picked(0));
                    say(window, Message::Tags(one));
                },
                |window, _| say(window, Message::Tags(TagMessage::AllTagsOpened)),
            ),
        );
        report(
            "在那一列里换一个",
            timed(&mut window, nothing, |window, round| {
                let other = TagMessage::PageTagPicked(picked(round));
                say(window, Message::Tags(other));
            }),
        );
    }
}
