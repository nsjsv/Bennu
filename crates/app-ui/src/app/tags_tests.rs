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
    editor.original = Some(TargetTags {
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
    editor.edits.push(TagEdit::Remove(red_work.clone()));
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
        .edits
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

/// 右键菜单里：部分有的标签是横杠，点一下两个都加上，写进文件自己的属性。
#[tokio::test]
async fn the_menu_marks_partial_tags_and_a_click_tags_every_selected_item() {
    let (directory, first, second) = two_files();
    let root = first.parent().unwrap().to_path_buf();
    let mut browser = browser_listing(&root).await;
    browser.tab_mut().selected_paths.insert(first.clone());
    browser.tab_mut().selected_paths.insert(second.clone());
    let pane = browser.active_pane_id();

    let opened = browser.update(Message::EntryRightClicked(pane, first.clone()));
    drive(&mut browser, opened).await;

    let members = tag_members(&browser);
    let work = members
        .iter()
        .find(|row| row.label == "工作")
        .expect("the selection's tag is listed");
    assert_eq!(work.mark, RowMark::Mixed);
    assert!(members.last().unwrap().label.contains("Edit Tags"));

    let toggled = browser.update(work.press_message());
    drive(&mut browser, toggled).await;

    assert_eq!(tags_on(&first), [gray("工作")]);
    assert_eq!(tags_on(&second), [gray("工作")]);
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
    assert!(browser.tag_editor.as_ref().unwrap().original.is_some());

    drop(browser.update(Message::Tags(TagMessage::EditorTagAdded(
        " 发票 ".to_owned(),
    ))));
    drop(browser.update(Message::Tags(TagMessage::EditorTagAdded("a,b".to_owned()))));
    let editor = browser.tag_editor.as_ref().unwrap();
    assert!(editor.input_error.is_some(), "a comma is refused");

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

    drop(browser.update(Message::Tags(TagMessage::EditorInputChanged(
        "a,b".to_owned(),
    ))));
    drop(browser.update(Message::Tags(TagMessage::EditorConfirmed)));
    let editor = browser
        .tag_editor
        .as_ref()
        .expect("a bad name keeps the dialog open");
    assert!(editor.input_error.is_some());
    assert_eq!(editor.input, "a,b");

    drop(browser.update(Message::Tags(TagMessage::EditorInputChanged(
        "发票".to_owned(),
    ))));
    let confirmed = browser.update(Message::Tags(TagMessage::EditorConfirmed));
    drive(&mut browser, confirmed).await;

    assert!(browser.tag_editor.is_none());
    assert_eq!(names_on(&second), ["发票"]);
    drop(directory);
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

#[test]
fn known_tags_feed_the_sidebar_and_a_sidebar_tag_opens_its_search() {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(std::env::temp_dir());

    let known = vec![tag("工作", TagColor::Red), tag("工作", TagColor::Blue)];
    drop(browser.update(Message::Tags(TagMessage::KnownTagsChanged(known.clone()))));
    assert_eq!(browser.known_tags, known);

    drop(browser.update(Message::Tags(TagMessage::SidebarTagOpened(
        known[1].clone(),
    ))));
    let blue_work = [file_search::TagFilter {
        name: "工作".to_owned(),
        color: Some(TagColor::Blue),
    }];
    let search = browser.active_search().expect("the search page is open");
    assert_eq!(search.filters.required_tags, blue_work);
    assert!(search.input.is_empty());
    let query = search
        .run
        .active_query
        .as_ref()
        .expect("the tag alone is searched, not left waiting for words");
    assert_eq!(query.terms, "");
    assert_eq!(query.filters.required_tags, blue_work);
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

/// 侧栏那排颜色：收着时列出全部；展开时只有用到的颜色（按固定顺序），挑一个只列它的标签，
/// 同名别的颜色的不算；挑中的颜色已经没有标签就当没挑。
#[test]
fn the_sidebar_color_row_lists_used_colors_and_narrows_the_tags() {
    let known = [
        tag("发票", TagColor::Blue),
        tag("工作", TagColor::Red),
        tag("工作", TagColor::Blue),
        gray("旅行"),
    ];
    let listed = |list: &SidebarTagList<'_>| {
        list.tags
            .iter()
            .map(|tag| (*tag).clone())
            .collect::<Vec<_>>()
    };

    let folded = SidebarTagColors::Folded.list(&known);
    assert!(folded.color_row.is_none());
    assert_eq!(listed(&folded), known);

    let shown = SidebarTagColors::Shown { only: None }.list(&known);
    assert_eq!(
        shown.color_row,
        Some((vec![TagColor::Red, TagColor::Blue, TagColor::Gray], None))
    );
    assert_eq!(listed(&shown), known);

    let blue = SidebarTagColors::Shown {
        only: Some(TagColor::Blue),
    }
    .list(&known);
    assert_eq!(listed(&blue), [known[0].clone(), known[2].clone()]);

    let unused = SidebarTagColors::Shown {
        only: Some(TagColor::Green),
    }
    .list(&known);
    assert_eq!(unused.color_row.as_ref().unwrap().1, None);
    assert_eq!(listed(&unused), known);
}

/// 点已挑中的颜色回到全部；收起那排颜色就不再挑，再展开是全部。
#[test]
fn folding_the_color_row_forgets_the_picked_color() {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    let send = |browser: &mut FileBrowser, message: TagMessage| {
        drop(browser.update(Message::Tags(message)));
        browser.sidebar_tag_colors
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
