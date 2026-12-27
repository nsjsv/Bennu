//! 主窗口里的标签：侧栏就地打名字、「标签…」浮窗，真的画出来、按键点按着走一遍。

use bennu_sidebar::{DEFAULT_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH, MIN_SIDEBAR_WIDTH};
use file_core::TagColor;
use file_search::{TagFilter, TagJoin};
use tondo::{InputEvent, Key, KeyInput, Modifiers, PointerButton, Rect};
use tondo_ui::{nav_sizes, Dots, Item, List, MenuButton, TextInput, MAIN_WINDOW};

use super::test_window::{Window, SIZE};
use super::MainShell;
use crate::app::tags::{TagMessage, TagNamingTarget, TagSurface};
use crate::model::search::TagsView;
use crate::model::{BrowserViewMode, Message};

/// 空文件夹的主窗口。
fn window() -> Window {
    Window::showing(BrowserViewMode::List, Vec::new())
}

fn typed(window: &mut Window, words: &str) {
    for letter in words.chars() {
        window.send(InputEvent::Key(KeyInput {
            key: Key::Other,
            text: Some(letter.to_string()),
            modifiers: Modifiers::default(),
        }));
    }
}

/// 从侧栏标题上的「+」开始新建。
fn naming(window: &mut Window) {
    let target = TagNamingTarget::New { under: None };
    window.run(Message::Tags(TagMessage::NamingStarted(
        TagSurface::Sidebar,
        target,
    )));
}

fn has_tag(window: &Window, name: &str) -> bool {
    let mut tags = window.browser().all_tags.iter();
    tags.any(|tag| tag.name.as_str() == name)
}

fn fields(window: &Window) -> usize {
    window
        .runtime
        .bounds_of::<TextInput<MainShell>>(MAIN_WINDOW)
        .len()
}

/// 框一出来就能打字，回车建好收起；Esc 不建；点别处照打好的建。
#[test]
fn a_tag_named_in_the_sidebar_is_made_by_enter_or_by_pressing_elsewhere() {
    let mut window = window();
    let without = fields(&window);

    naming(&mut window);
    assert_eq!(fields(&window), without + 1);
    typed(&mut window, "one");
    window.key(Key::Enter);
    assert!(has_tag(&window, "one"));
    assert_eq!(fields(&window), without, "收起了");

    naming(&mut window);
    typed(&mut window, "two");
    window.key(Key::Escape);
    assert!(!has_tag(&window, "two"));
    assert!(window.browser().tag_naming.is_none());

    naming(&mut window);
    typed(&mut window, "three");
    let blank = window.blank_of(0);
    window.press(blank, PointerButton::Primary);
    assert!(has_tag(&window, "three"));
    assert!(window.browser().tag_naming.is_none());
}

/// 侧栏多窄、在「所有标签」那一列里，七种颜色都露全：放不下时一起收紧，第一个始终和下面标签的圆点对齐。
#[test]
fn every_color_fits_across_a_narrow_row() {
    let mut window = window();
    let check = |window: &mut Window, surface: TagSurface, left: i32| {
        let dots = |window: &Window| -> Vec<Rect> {
            let all = window.runtime.bounds_of::<Dots>(MAIN_WINDOW).into_iter();
            all.filter(|dot| dot.x >= left).collect()
        };
        let mark = dots(window)[0];
        let target = TagNamingTarget::New { under: None };
        window.run(Message::Tags(TagMessage::NamingStarted(surface, target)));
        // 头一个是打名字那一行自己的圆点。
        let colors = &dots(window)[1..=TagColor::ALL.len()];
        let middle = |dot: Rect| 2 * dot.x + dot.width;
        assert_eq!(middle(colors[0]), middle(mark), "{surface:?}");
        for pair in colors.windows(2) {
            assert_eq!(pair[0].width, pair[1].width, "{surface:?}");
            assert_eq!(pair[0].y, pair[1].y, "{surface:?}");
            assert!(pair[0].right() < pair[1].x, "{surface:?}");
        }
        window.key(Key::Escape);
    };
    for width in [MIN_SIDEBAR_WIDTH, DEFAULT_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH] {
        window.change(move |shell| shell.browser.sidebar_width_when_shown = width);
        check(&mut window, TagSurface::Sidebar, 0);
    }
    window.run(Message::Tags(TagMessage::AllTagsOpened));
    check(&mut window, TagSurface::Page, MAX_SIDEBAR_WIDTH as i32);
}

/// 点侧栏最下面的「所有标签」：文件左边滑出一列，勾没勾选的都在；点一个，右边换成带着它的，那一列还在；点侧栏里的标签就收起。
#[test]
fn the_page_of_all_tags_lists_them_beside_what_has_the_picked_one() {
    let mut window = window();
    let hidden = Message::Tags(TagMessage::ShownInSidebar("red".to_owned(), false));
    window.run(hidden);
    let files = |window: &Window| window.runtime.bounds_of::<List<MainShell>>(MAIN_WINDOW)[0];
    let marks = |window: &Window| window.runtime.bounds_of::<Dots>(MAIN_WINDOW);
    let (alone, in_sidebar) = (files(&window), marks(&window));
    assert_eq!(in_sidebar.len(), TagColor::ALL.len() - 1);

    // 「所有标签」紧接在最后一个标签下面。
    let last = in_sidebar[in_sidebar.len() - 1];
    let step = nav_sizes::ROW_HEIGHT + nav_sizes::ROW_GAP;
    let all = (
        f64::from(last.x + 30),
        f64::from(last.y + 6) + f64::from(step),
    );
    window.press(all, PointerButton::Primary);
    assert_eq!(
        files(&window).x,
        alone.x + 208 + 1,
        "给那一列和一道线让出地方"
    );
    // 地址栏里的圆点在文件区上面，不算。
    let column = |window: &Window| -> Vec<Rect> {
        let beside = |dot: &Rect| dot.x >= alone.x && dot.y >= alone.y;
        marks(window).into_iter().filter(beside).collect()
    };
    let listed = column(&window);
    assert_eq!(listed.len(), TagColor::ALL.len(), "没勾选的也在");

    let first = (f64::from(listed[0].x + 30), f64::from(listed[0].y + 6));
    window.press(first, PointerButton::Primary);
    let shown = |window: &Window| {
        let search = window.browser().active_search().expect("看着标签");
        let only = search.filters.tags.only();
        (search.tags_view(), only.map(|tag| tag.name.clone()))
    };
    let picked = Some(window.browser().all_tags[0].name.as_str().to_owned());
    assert_eq!(shown(&window), (Some(TagsView::All), picked));
    assert_eq!(column(&window).len(), listed.len(), "那一列还在");

    let beside = (
        f64::from(in_sidebar[2].x + 30),
        f64::from(in_sidebar[2].y + 6),
    );
    window.press(beside, PointerButton::Primary);
    assert_eq!(shown(&window).0, Some(TagsView::One));
    assert!(column(&window).is_empty(), "那一列收起了");
}

/// 看着标签时文件上面有一条：两个标签中间的字点一下换「且」「或」，点 × 拿掉前一个，「更多筛选」在下面拉出筛选条、再点收起。
#[test]
fn the_bar_above_the_files_joins_drops_and_opens_the_other_filters() {
    let mut window = window();
    let files = window.runtime.bounds_of::<List<MainShell>>(MAIN_WINDOW)[0];
    let tags = window.browser().all_tags.iter().take(2);
    let tags: Vec<TagFilter> = tags
        .map(|tag| TagFilter {
            name: tag.name.as_str().to_owned(),
            color: None,
        })
        .collect();
    // 只派发，不去连搜索服务。
    let say = |window: &mut Window, message: Message| {
        window.change(move |shell| drop(shell.browser.update(message)));
        window.settle();
    };
    let first = TagMessage::SidebarTagOpened(tags[0].clone());
    say(&mut window, Message::Tags(first));
    // 底栏也有一个带菜单的，不算。
    let in_files =
        |rect: &Rect| rect.x >= files.x && rect.y >= files.y && rect.bottom() <= files.bottom();
    // 能点的字：两个标签中间的、「更多筛选」。
    let words = |window: &Window| -> Vec<Rect> {
        let all = window.runtime.bounds_of::<Item<MainShell>>(MAIN_WINDOW);
        all.into_iter().filter(in_files).collect()
    };
    // 带菜单的：这一条里是「再选标签」「不要」，下面的筛选条有好几个。
    let menus = |window: &Window| {
        let all = window
            .runtime
            .bounds_of::<MenuButton<MainShell>>(MAIN_WINDOW);
        all.into_iter().filter(in_files).count()
    };
    let middle = |rect: Rect| {
        let (x, y) = (rect.x + rect.width / 2, rect.y + rect.height / 2);
        (f64::from(x), f64::from(y))
    };
    assert_eq!(words(&window).len(), 1, "只有一个标签，没有可并的");

    say(&mut window, Message::SearchTagToggled(tags[1].clone()));
    let [join, more] = words(&window)[..] else {
        panic!("中间的字和「更多筛选」");
    };
    let used = |window: &Window| {
        let search = window.browser().active_search().expect("看着标签");
        search.filters.tags.clone()
    };
    window.press(middle(join), PointerButton::Primary);
    assert_eq!(used(&window).join, TagJoin::Any);

    window.press(middle(more), PointerButton::Primary);
    window.settle();
    assert!(menus(&window) > 2, "筛选条在下面");
    window.press(middle(more), PointerButton::Primary);
    window.settle();
    assert_eq!(menus(&window), 2);
    assert_eq!(used(&window).wanted, tags, "收起筛选条，标签还在");

    let (x, y) = middle(join);
    let remove_first = (x - f64::from(join.width / 2) - 20.0, y);
    window.press(remove_first, PointerButton::Primary);
    assert_eq!(used(&window).wanted, tags[1..]);
}

/// 点「标签」两个字收起整组，再点展开。
#[test]
fn pressing_the_tags_caption_folds_the_section() {
    let mut window = window();
    let marks = |window: &Window| window.runtime.bounds_of::<Dots>(MAIN_WINDOW).len();
    let first = window.runtime.bounds_of::<Dots>(MAIN_WINDOW)[0];
    let up = nav_sizes::ROW_HEIGHT / 2.0 + nav_sizes::CAPTION_HEIGHT / 2.0;
    let caption = (
        f64::from(first.x + 10),
        f64::from(first.y + first.height / 2) - f64::from(up),
    );
    let listed = marks(&window);
    window.press(caption, PointerButton::Primary);
    assert_eq!(marks(&window), 0);
    window.press(caption, PointerButton::Primary);
    assert_eq!(marks(&window), listed);
}

/// 浮窗开着时键都归它：打字找，上下键挪高亮，文件区不动；点外面收起。
#[test]
fn the_tag_popover_keeps_the_keyboard_until_a_press_outside() {
    let mut window = window();
    let targets = [std::path::PathBuf::from("/files/a.txt")].into();
    window.run(Message::Tags(TagMessage::EditorRequested(targets)));
    let highlighted = |window: &Window| {
        let editor = window.browser().tag_editor.as_ref().expect("浮窗开着");
        (editor.input.clone(), editor.highlighted)
    };
    window.key(Key::Down);
    window.key(Key::Down);
    assert_eq!(highlighted(&window), (String::new(), 2));
    typed(&mut window, "e");
    assert_eq!(
        highlighted(&window),
        ("e".to_owned(), 0),
        "重新找从头一行起"
    );

    let outside = (f64::from(SIZE.width) - 40.0, f64::from(SIZE.height) - 120.0);
    window.press(outside, PointerButton::Primary);
    assert!(window.browser().tag_editor.is_none());
}
