use std::path::Path;

use super::*;
use crate::app::task_driving_tests::drive;
use crate::context_menu_rows::{file_context_menu_rows, MenuRow, RowMark};
use crate::model::{BrowserLocation, FileContextMenuExpansion};

fn tag(name: &str, color: TagColor) -> Tag {
    Tag {
        name: TagName::parse(name).unwrap(),
        color,
    }
}

fn gray(name: &str) -> Tag {
    tag(name, TagColor::Gray)
}

fn set_tags(path: &Path, value: &str) {
    xattr::set(path, file_core::TAGS_ATTRIBUTE, value.as_bytes()).unwrap();
}

fn set_colors(path: &Path, value: &str) {
    xattr::set(path, file_core::TAG_COLORS_ATTRIBUTE, value.as_bytes()).unwrap();
}

fn tags_on(path: &Path) -> Vec<Tag> {
    file_core::read_tags(path).unwrap()
}

fn names_on(path: &Path) -> Vec<String> {
    tags_on(path)
        .iter()
        .map(|tag| tag.name.as_str().to_owned())
        .collect()
}

/// 两个文件，第一个已经有（灰色的）「工作」。
fn two_files() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().canonicalize().unwrap();
    let first = root.join("a.txt");
    let second = root.join("b.txt");
    std::fs::write(&first, b"a").unwrap();
    std::fs::write(&second, b"b").unwrap();
    set_tags(&first, "工作");
    (directory, first, second)
}

async fn browser_listing(directory: &Path) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(directory.to_path_buf());
    browser.system_focused_window = Some(iced::window::Id::unique());
    let load = browser.navigate_to(
        directory.to_path_buf(),
        crate::model::NavigationMode::RecordHistory,
    );
    drive(&mut browser, load).await;
    browser
}

fn editor_over(files: Vec<Vec<Tag>>, known: Vec<Tag>) -> TagEditorState {
    let mut editor =
        TagEditorState::new(files.iter().map(|_| PathBuf::from("/x")).collect(), known);
    editor.edited.accept_read(TargetTags {
        files,
        unavailable: 0,
    });
    editor
}

fn rows(editor: &TagEditorState) -> Vec<(Tag, TagPresence)> {
    editor
        .shown()
        .unwrap()
        .rows()
        .map(|(tag, presence)| (tag.clone(), presence))
        .collect()
}

#[test]
fn a_selection_counts_each_tag_and_what_cannot_hold_tags() {
    let (directory, first, second) = two_files();
    set_tags(&second, "工作,发票");
    let missing = directory.path().join("gone.txt");

    let read = TargetTags::read(&[first, second, missing]).counted(&[]);

    assert_eq!(read.items, 3);
    assert_eq!(read.unavailable, 1);
    assert_eq!(read.presence(&gray("工作")), TagPresence::Some);
    assert_eq!(read.presence(&gray("发票")), TagPresence::Some);
    assert_eq!(read.presence(&gray("旅行")), TagPresence::None);
    // 同名别的颜色是另一个标签。
    assert_eq!(
        read.presence(&tag("工作", TagColor::Red)),
        TagPresence::None
    );
}

#[test]
fn clicking_a_tag_adds_it_unless_every_item_has_it() {
    let red_work = tag("工作", TagColor::Red);
    let both = SelectionTags {
        items: 2,
        counts: vec![(red_work.clone(), 2), (gray("发票"), 1)],
        unavailable: 0,
    };
    assert_eq!(toggle_edit(&both, &red_work), TagEdit::Remove(red_work));
    assert_eq!(
        toggle_edit(&both, &gray("发票")),
        TagEdit::Add(gray("发票"))
    );
    let blue_work = tag("工作", TagColor::Blue);
    assert_eq!(toggle_edit(&both, &blue_work), TagEdit::Add(blue_work));
}

#[test]
fn the_editor_previews_what_the_files_will_have_and_suggests_known_tags() {
    let red_work = tag("工作", TagColor::Red);
    let mut editor = editor_over(
        vec![vec![red_work.clone()], vec![red_work.clone(), gray("发票")]],
        vec![red_work.clone(), tag("工作室", TagColor::Red), gray("旅行")],
    );
    editor.edited.push(TagEdit::Remove(red_work.clone()));
    editor.add(gray("发票"));
    editor.add(tag("新", TagColor::Blue));
    editor.input = "工".to_owned();

    assert_eq!(
        rows(&editor),
        [
            (gray("发票"), TagPresence::All),
            (tag("新", TagColor::Blue), TagPresence::All),
        ]
    );
    assert_eq!(
        editor.suggestions(),
        [&red_work, &tag("工作室", TagColor::Red)]
    );
    // 加了又去掉的新标签不留下。
    editor
        .edited
        .push(TagEdit::Remove(tag("新", TagColor::Blue)));
    assert_eq!(rows(&editor), [(gray("发票"), TagPresence::All)]);
}

/// 列表里给只在部分项上的标签换颜色：带着的换，没带的不多出来。
#[tokio::test]
async fn recoloring_a_row_changes_only_the_items_that_carry_it() {
    let (directory, first, second) = two_files();
    set_colors(&first, "工作\tred");
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    let opened = browser.update(Message::Tags(TagMessage::EditorRequested(vec![
        first.clone(),
        second.clone(),
    ])));
    drive(&mut browser, opened).await;
    let red_work = tag("工作", TagColor::Red);

    drop(browser.update(Message::Tags(TagMessage::EditorColorChosen(
        EditorColorTarget::Tag(red_work),
        TagColor::Blue,
    ))));
    assert_eq!(
        rows(browser.tag_editor.as_ref().unwrap()),
        [(tag("工作", TagColor::Blue), TagPresence::Some)]
    );
    let confirmed = browser.update(Message::Tags(TagMessage::EditorConfirmed));
    drive(&mut browser, confirmed).await;

    assert_eq!(tags_on(&first), [tag("工作", TagColor::Blue)]);
    assert_eq!(tags_on(&second), []);
    drop(directory);
}

fn tag_members(browser: &FileBrowser) -> Vec<MenuRow> {
    let Some(ContextMenuState::FileArea(menu)) = &browser.context_menu else {
        panic!("the file menu is open");
    };
    let rows = file_context_menu_rows(
        menu,
        &browser.user_config.context_menus,
        iced::keyboard::Modifiers::default(),
        browser.user_config.file_grouping,
    );
    rows.into_iter()
        .find(|row| row.expansion() == Some(FileContextMenuExpansion::Tags))
        .expect("the menu has a Tags row")
        .members()
        .to_vec()
}

fn marks(members: &[MenuRow]) -> Vec<(String, RowMark)> {
    members
        .iter()
        .filter(|row| row.dot.is_some())
        .map(|row| (row.label.clone(), row.mark))
        .collect()
}

/// 右键菜单里：部分有的标签是横杠，点一下两个都加上，写进文件自己的属性。菜单不关，勾马上跟着变、
/// 行不挪位置，接着点别的标签也写进去；同一个再点一次就都去掉。
#[tokio::test]
async fn the_menu_marks_partial_tags_and_a_click_tags_every_selected_item() {
    let (directory, first, second) = two_files();
    let root = first.parent().unwrap().to_path_buf();
    let mut browser = browser_listing(&root).await;
    browser.known_tags = vec![gray("发票")];
    browser.tab_mut().selected_paths.insert(first.clone());
    browser.tab_mut().selected_paths.insert(second.clone());
    let pane = browser.active_pane_id();

    let opened = browser.update(Message::EntryRightClicked(pane, first.clone()));
    drive(&mut browser, opened).await;

    let members = tag_members(&browser);
    assert_eq!(
        marks(&members),
        [
            ("工作".to_owned(), RowMark::Mixed),
            ("发票".to_owned(), RowMark::None)
        ]
    );
    assert!(members.last().unwrap().label.contains("Edit Tags"));

    let toggled = browser.update(members[0].press_message());
    let invoice = browser.update(members[1].press_message());
    drive(&mut browser, Task::batch([toggled, invoice])).await;

    assert_eq!(
        marks(&tag_members(&browser)),
        [
            ("工作".to_owned(), RowMark::Checked),
            ("发票".to_owned(), RowMark::Checked)
        ],
        "the menu stays open and shows what was written"
    );
    assert_eq!(tags_on(&first), [gray("工作"), gray("发票")]);
    assert_eq!(tags_on(&second), [gray("工作"), gray("发票")]);

    let removed = browser.update(members[0].press_message());
    drive(&mut browser, removed).await;
    assert_eq!(tags_on(&first), [gray("发票")]);
    assert_eq!(tags_on(&second), [gray("发票")]);
    drop(directory);
}

/// 写到一半又来一批：等前一批写完再写，后一批读到的是前一批写完的样子，谁也不冲掉谁。
#[tokio::test]
async fn tag_writes_wait_for_the_one_before() {
    let (directory, first, _) = two_files();
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());

    let started = browser
        .tag_writes
        .write(vec![first.clone()], vec![TagEdit::Add(gray("发票"))]);
    let queued = browser
        .tag_writes
        .write(vec![first.clone()], vec![TagEdit::Add(gray("合同"))]);
    assert_eq!(
        browser.tag_writes.waiting.len(),
        1,
        "the second batch waits"
    );
    drive(&mut browser, Task::batch([started, queued])).await;

    assert_eq!(names_on(&first), ["工作", "发票", "合同"]);
    assert!(!browser.tag_writes.writing);
    drop(directory);
}

/// 编辑对话框：新加的标签拿一个还没人用的颜色，「完成」时名字和颜色都写进文件。
#[tokio::test]
async fn the_editor_writes_new_tags_with_their_colors() {
    let (directory, first, _) = two_files();
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());

    let opened = browser.update(Message::Tags(TagMessage::EditorRequested(vec![
        first.clone()
    ])));
    drive(&mut browser, opened).await;
    assert!(browser.tag_editor.as_ref().unwrap().shown().is_some());

    drop(browser.update(Message::Tags(TagMessage::EditorTagAdded(
        " 发票 ".to_owned(),
    ))));

    let confirmed = browser.update(Message::Tags(TagMessage::EditorConfirmed));
    drive(&mut browser, confirmed).await;

    assert!(browser.tag_editor.is_none());
    assert_eq!(tags_on(&first), [gray("工作"), tag("发票", TagColor::Red)]);
    drop(directory);
}

/// 框里打了字没回车就点「完成」：字也算一个标签写进去；名字不行就不关，报错留着。
#[tokio::test]
async fn done_adds_the_tag_still_in_the_input() {
    let (directory, _, second) = two_files();
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    let opened = browser.update(Message::Tags(TagMessage::EditorRequested(vec![
        second.clone()
    ])));
    drive(&mut browser, opened).await;

    let too_long = "长".repeat(100);
    drop(browser.update(Message::Tags(TagMessage::EditorInputChanged(
        too_long.clone(),
    ))));
    drop(browser.update(Message::Tags(TagMessage::EditorConfirmed)));
    let editor = browser
        .tag_editor
        .as_ref()
        .expect("a bad name keeps the dialog open");
    assert!(editor.input_error.is_some());
    assert_eq!(editor.input, too_long);

    drop(browser.update(Message::Tags(TagMessage::EditorInputChanged(
        "发票".to_owned(),
    ))));
    let confirmed = browser.update(Message::Tags(TagMessage::EditorConfirmed));
    drive(&mut browser, confirmed).await;

    assert!(browser.tag_editor.is_none());
    assert_eq!(names_on(&second), ["发票"]);
    drop(directory);
}

/// 打逗号（中英文都算）就把逗号前的加成标签，框里只留后面的；空段跳过；一段不行就停住报错，
/// 框里的字原样留着。
#[test]
fn commas_in_the_input_add_each_name_before_them() {
    let mut editor = editor_over(vec![Vec::new()], Vec::new());
    let names = |editor: &TagEditorState| {
        rows(editor)
            .into_iter()
            .map(|(tag, _)| tag.name.as_str().to_owned())
            .collect::<Vec<_>>()
    };

    editor.type_input("工作，, 发票,合".to_owned());
    assert_eq!(names(&editor), ["发票", "工作"]);
    assert_eq!(editor.input, "合");
    assert!(editor.input_error.is_none());

    let bad = format!("{},同", "长".repeat(100));
    editor.type_input(bad.clone());
    assert!(editor.input_error.is_some());
    assert_eq!(editor.input, bad);
    assert_eq!(names(&editor), ["发票", "工作"]);
}

/// 补全也看每一层：打「发」提示「工作/发票」。
#[test]
fn suggestions_match_any_level_of_a_name() {
    let known = vec![gray("工作/发票"), gray("发布"), gray("旅行")];
    let mut editor = editor_over(vec![Vec::new()], known);
    editor.type_input("发".to_owned());
    let suggested = editor
        .suggestions()
        .into_iter()
        .map(|tag| tag.name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(suggested, ["工作/发票", "发布"]);
}

#[tokio::test]
async fn a_change_that_fails_says_why_per_reason() {
    let (directory, first, _) = two_files();
    let missing = directory.path().join("gone.txt");
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());

    let written = write_tags_command(
        vec![first.clone(), missing],
        vec![TagEdit::Add(gray("发票"))],
    );
    drive(&mut browser, written).await;

    assert_eq!(names_on(&first), ["工作", "发票"]);
    let shown = browser.current_error().expect("the failure is told");
    assert!(shown.contains("no longer exists"), "{shown}");
}

fn any_color(name: &str) -> file_search::TagFilter {
    file_search::TagFilter {
        name: name.to_owned(),
        color: None,
    }
}

/// 侧栏一行按名字合成：点了是这一支、哪种颜色都算，没有搜索词也马上搜。
#[test]
fn known_tags_feed_the_sidebar_and_a_sidebar_tag_opens_its_search() {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(std::env::temp_dir());

    let known = vec![tag("工作", TagColor::Red), tag("工作", TagColor::Blue)];
    drop(browser.update(Message::Tags(TagMessage::KnownTagsChanged(known.clone()))));
    assert_eq!(browser.known_tags, known);
    let list = browser.sidebar_tags.list(&browser.known_tags);
    assert_eq!(list.rows.len(), 1, "one name in two colors is one row");

    let filter = list.filter(&list.rows[0]);
    drop(browser.update(Message::Tags(TagMessage::SidebarTagOpened(filter))));
    let work = [any_color("工作")];
    let search = browser.active_search().expect("the search page is open");
    assert_eq!(search.filters.required_tags, work);
    assert!(search.input.is_empty());
    let query = search
        .run
        .active_query
        .as_ref()
        .expect("the tag alone is searched, not left waiting for words");
    assert_eq!(query.terms, "");
    assert_eq!(query.filters.required_tags, work);
}

/// Ctrl+点把标签加进当前搜索，再 Ctrl+点去掉；不按 Ctrl 换成只按这一个找。
#[test]
fn ctrl_clicking_a_sidebar_tag_adds_it_to_the_search_and_takes_it_out_again() {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(std::env::temp_dir());
    let required = |browser: &FileBrowser| {
        browser
            .active_search()
            .map(|search| search.filters.required_tags.clone())
    };
    let open = |browser: &mut FileBrowser, name: &str| {
        drop(browser.update(Message::Tags(TagMessage::SidebarTagOpened(any_color(name)))));
    };

    browser.keyboard_modifiers = iced::keyboard::Modifiers::CTRL;
    open(&mut browser, "工作");
    assert_eq!(
        required(&browser),
        Some(vec![any_color("工作")]),
        "outside a search Ctrl+click opens one"
    );
    open(&mut browser, "发票");
    assert_eq!(
        required(&browser),
        Some(vec![any_color("工作"), any_color("发票")])
    );
    open(&mut browser, "工作");
    assert_eq!(required(&browser), Some(vec![any_color("发票")]));

    browser.keyboard_modifiers = iced::keyboard::Modifiers::default();
    open(&mut browser, "旅行");
    assert_eq!(required(&browser), Some(vec![any_color("旅行")]));
}

/// 有下层的行默认收着；点箭头展开，再点收起。
#[test]
fn sidebar_tags_with_levels_below_fold_and_unfold() {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.known_tags = vec![gray("工作"), tag("工作/发票", TagColor::Blue)];
    let labels = |browser: &FileBrowser| {
        browser
            .sidebar_tags
            .list(&browser.known_tags)
            .rows
            .into_iter()
            .map(|row| row.label)
            .collect::<Vec<_>>()
    };

    assert_eq!(labels(&browser), ["工作"]);
    let toggle = TagMessage::SidebarTagFoldToggled("工作".to_owned());
    drop(browser.update(Message::Tags(toggle.clone())));
    assert_eq!(labels(&browser), ["工作", "发票"]);
    drop(browser.update(Message::Tags(toggle)));
    assert_eq!(labels(&browser), ["工作"]);
}

#[test]
fn tag_filters_are_read_from_the_find_box() {
    let found = crate::super_box::read_find_query("报告 标签:工作,发票 tag:旅行").unwrap();
    assert_eq!(found.terms, "报告");
    let any_color = |name: &str| file_search::TagFilter {
        name: name.to_owned(),
        color: None,
    };
    assert_eq!(
        found.search_filters.required_tags,
        [any_color("工作"), any_color("发票"), any_color("旅行")]
    );
}

/// 显示出来的条目在后台读标签：有的显示出来，没有的也算读过，不会一直挂在「在读」里。
#[tokio::test]
async fn shown_entries_get_their_tags_read_once() {
    let (directory, first, second) = two_files();
    let root = first.parent().unwrap().to_path_buf();

    let mut browser = browser_listing(&root).await;
    let tags_of = |browser: &FileBrowser, path: &Path| {
        browser
            .tab()
            .entries
            .iter()
            .find(|entry| entry.path() == path)
            .and_then(|entry| entry.tags().map(<[Tag]>::to_vec))
    };

    assert_eq!(tags_of(&browser, &first), Some(vec![gray("工作")]));
    assert_eq!(tags_of(&browser, &second), Some(Vec::new()));
    let shown = browser.tab().entries.clone();
    let scope = crate::thumbnail_cache::ThumbnailScope::PaneLocation {
        pane_id: browser.active_pane_id().key(),
        location: crate::model::LocationKey::Directory(root.clone()),
    };
    browser.entry_attribute_reads.want(scope, &shown);
    assert!(browser.entry_attribute_reads.take_resting(|_| false).is_empty());
    drop(directory);
}

/// 滚动中一闪而过的行不读标签，停下来才读停住时看得见的。
#[tokio::test]
async fn tags_are_read_once_the_view_stops_scrolling() {
    let (directory, first, _) = two_files();
    let root = first.parent().unwrap().to_path_buf();
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(root.clone());
    browser.system_focused_window = Some(iced::window::Id::unique());
    let pane = browser.active_pane_id();
    let moving = browser.update(Message::ListScrolled(
        pane,
        0.0,
        iced::Rectangle::with_size(iced::Size::new(800.0, 600.0)),
        bennu_theme::scroll_report::ScrollMotion::Moving,
    ));
    drive(&mut browser, moving).await;
    let load = browser.navigate_to(root.clone(), crate::model::NavigationMode::RecordHistory);
    drive(&mut browser, load).await;
    let tags_of_first = |browser: &FileBrowser| {
        browser
            .tab()
            .entries
            .iter()
            .find(|entry| entry.path() == first)
            .and_then(|entry| entry.tags().map(<[Tag]>::to_vec))
    };
    assert_eq!(tags_of_first(&browser), None);

    let resting = browser.update(Message::ListScrolled(
        pane,
        0.0,
        iced::Rectangle::with_size(iced::Size::new(800.0, 600.0)),
        bennu_theme::scroll_report::ScrollMotion::Resting,
    ));
    drive(&mut browser, resting).await;

    assert_eq!(tags_of_first(&browser), Some(vec![gray("工作")]));
    drop(directory);
}

/// 侧栏那排颜色：收着时列出全部；展开时只有用到的颜色（按固定顺序），挑一个只列它的标签，点开
/// 也只找这个颜色；挑中的颜色已经没有标签就当没挑。
#[test]
fn the_sidebar_color_row_lists_used_colors_and_narrows_the_tags() {
    let known = [
        tag("发票", TagColor::Blue),
        tag("工作", TagColor::Red),
        tag("工作", TagColor::Blue),
        gray("旅行"),
    ];
    let listed = |colors: SidebarTagColors| {
        let list = SidebarTags {
            colors,
            ..SidebarTags::default()
        }
        .list(&known);
        let rows = list
            .rows
            .iter()
            .map(|row| (row.label.clone(), row.colors.clone()))
            .collect::<Vec<_>>();
        let filters = list
            .rows
            .iter()
            .map(|row| list.filter(row).color)
            .collect::<Vec<_>>();
        (list.color_row, rows, filters)
    };
    let all = vec![
        ("发票".to_owned(), vec![TagColor::Blue]),
        ("工作".to_owned(), vec![TagColor::Red, TagColor::Blue]),
        ("旅行".to_owned(), vec![TagColor::Gray]),
    ];

    let (color_row, rows, filters) = listed(SidebarTagColors::Folded);
    assert!(color_row.is_none());
    assert_eq!(rows, all);
    assert_eq!(filters, [None, None, None]);

    let (color_row, rows, _) = listed(SidebarTagColors::Shown { only: None });
    assert_eq!(
        color_row,
        Some((vec![TagColor::Red, TagColor::Blue, TagColor::Gray], None))
    );
    assert_eq!(rows, all);

    let (_, rows, filters) = listed(SidebarTagColors::Shown {
        only: Some(TagColor::Blue),
    });
    assert_eq!(
        rows,
        [
            ("发票".to_owned(), vec![TagColor::Blue]),
            ("工作".to_owned(), vec![TagColor::Blue]),
        ]
    );
    assert_eq!(filters, [Some(TagColor::Blue), Some(TagColor::Blue)]);

    let (color_row, rows, _) = listed(SidebarTagColors::Shown {
        only: Some(TagColor::Green),
    });
    assert_eq!(color_row.unwrap().1, None);
    assert_eq!(rows, all);
}

/// 点已挑中的颜色回到全部；收起那排颜色就不再挑，再展开是全部。
#[test]
fn folding_the_color_row_forgets_the_picked_color() {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    let send = |browser: &mut FileBrowser, message: TagMessage| {
        drop(browser.update(Message::Tags(message)));
        browser.sidebar_tags.colors
    };

    assert_eq!(
        send(&mut browser, TagMessage::SidebarColorsToggled),
        SidebarTagColors::Shown { only: None }
    );
    assert_eq!(
        send(&mut browser, TagMessage::SidebarColorPicked(TagColor::Blue)),
        SidebarTagColors::Shown {
            only: Some(TagColor::Blue)
        }
    );
    assert_eq!(
        send(&mut browser, TagMessage::SidebarColorPicked(TagColor::Blue)),
        SidebarTagColors::Shown { only: None }
    );
    send(&mut browser, TagMessage::SidebarColorPicked(TagColor::Red));
    assert_eq!(
        send(&mut browser, TagMessage::SidebarColorsToggled),
        SidebarTagColors::Folded
    );
    assert_eq!(
        send(&mut browser, TagMessage::SidebarColorsToggled),
        SidebarTagColors::Shown { only: None }
    );
}

/// 输入框前的圆点就是要加的标签的颜色：没挑时新名字是下一个没人用的、已有一种颜色的名字是
/// 那种颜色；挑了就带着这个颜色加上，加完圆点回到自动。
#[tokio::test]
async fn a_new_tag_gets_the_color_picked_before_adding_it() {
    let (directory, first, _) = two_files();
    set_colors(&first, "工作\tred");
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    let opened = browser.update(Message::Tags(TagMessage::EditorRequested(vec![
        first.clone()
    ])));
    drive(&mut browser, opened).await;
    let typing = |browser: &mut FileBrowser, text: &str| {
        drop(browser.update(Message::Tags(TagMessage::EditorInputChanged(
            text.to_owned(),
        ))));
        browser.tag_editor.as_ref().unwrap().typed_tag_color()
    };

    assert_eq!(typing(&mut browser, "项目"), TagColor::Orange);
    assert_eq!(typing(&mut browser, "工作"), TagColor::Red);

    typing(&mut browser, "项目");
    drop(
        browser.update(Message::Tags(TagMessage::EditorColorsToggled(
            EditorColorTarget::Typed,
        ))),
    );
    assert!(browser
        .tag_editor
        .as_ref()
        .unwrap()
        .colors_open_at(&EditorColorTarget::Typed));
    drop(browser.update(Message::Tags(TagMessage::EditorColorChosen(
        EditorColorTarget::Typed,
        TagColor::Blue,
    ))));
    let editor = browser.tag_editor.as_ref().unwrap();
    assert_eq!(editor.typed_tag_color(), TagColor::Blue);
    assert!(editor.colors_open.is_none());

    drop(browser.update(Message::Tags(TagMessage::EditorTagAdded("项目".to_owned()))));
    let editor = browser.tag_editor.as_ref().unwrap();
    assert_eq!(editor.typed_color, None);
    assert_eq!(editor.typed_tag_color(), TagColor::Orange);

    let confirmed = browser.update(Message::Tags(TagMessage::EditorConfirmed));
    drive(&mut browser, confirmed).await;
    assert_eq!(
        tags_on(&first),
        [tag("工作", TagColor::Red), tag("项目", TagColor::Blue)]
    );
    drop(directory);
}

/// 名字已有两种颜色：猜不出要哪个，当新标签分一个没人用的颜色；点补全就是那个标签本身。
#[test]
fn a_name_known_in_several_colors_takes_a_fresh_color_unless_a_suggestion_is_picked() {
    let blue_work = tag("工作", TagColor::Blue);
    let mut editor = editor_over(
        vec![Vec::new()],
        vec![tag("工作", TagColor::Red), blue_work.clone()],
    );
    editor.input = "工作".to_owned();
    assert_eq!(editor.typed_tag_color(), TagColor::Orange);

    editor.add(blue_work.clone());
    assert_eq!(rows(&editor), [(blue_work, TagPresence::All)]);
    assert!(editor.input.is_empty());
}
