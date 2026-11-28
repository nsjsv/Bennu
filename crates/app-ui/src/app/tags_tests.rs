use std::path::Path;

use super::*;
use crate::app::task_driving_tests::drive;
use crate::context_menu_rows::{file_context_menu_rows, MenuRow, RowMark};
use crate::model::{BrowserLocation, FileContextMenuExpansion};

fn tag(name: &str) -> TagName {
    TagName::parse(name).unwrap()
}

fn set_tags(path: &Path, value: &str) {
    xattr::set(path, file_core::TAGS_ATTRIBUTE, value.as_bytes()).unwrap();
}

fn names_on(path: &Path) -> Vec<String> {
    file_core::read_tags(path)
        .unwrap()
        .iter()
        .map(|tag| tag.as_str().to_owned())
        .collect()
}

/// 两个文件，第一个已经有「工作」。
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

#[test]
fn a_selection_counts_each_tag_and_what_cannot_hold_tags() {
    let (directory, first, second) = two_files();
    set_tags(&second, "工作,发票");
    let missing = directory.path().join("gone.txt");

    let read = SelectionTags::read(&[first, second, missing]);

    assert_eq!(read.items, 3);
    assert_eq!(read.unavailable, 1);
    assert_eq!(read.presence(&tag("工作")), TagPresence::Some);
    assert_eq!(read.presence(&tag("发票")), TagPresence::Some);
    assert_eq!(read.presence(&tag("旅行")), TagPresence::None);
}

#[test]
fn clicking_a_tag_adds_it_unless_every_item_has_it() {
    let both = SelectionTags {
        items: 2,
        counts: vec![(tag("工作"), 2), (tag("发票"), 1)],
        unavailable: 0,
    };
    assert_eq!(toggle_change(&both, &tag("工作")).remove, [tag("工作")]);
    assert_eq!(toggle_change(&both, &tag("发票")).add, [tag("发票")]);
    assert_eq!(toggle_change(&both, &tag("旅行")).add, [tag("旅行")]);
}

#[test]
fn the_editor_lists_what_the_files_will_have_and_suggests_known_tags() {
    let mut editor = TagEditorState {
        targets: vec![PathBuf::from("/a"), PathBuf::from("/b")],
        original: Some(SelectionTags {
            items: 2,
            counts: vec![(tag("工作"), 2), (tag("发票"), 1)],
            unavailable: 0,
        }),
        added: Vec::new(),
        removed: Vec::new(),
        input: String::new(),
        input_error: None,
        colors: TagColors::default(),
        colors_open: None,
        known: vec![tag("工作"), tag("工作室"), tag("旅行")],
    };
    editor.remove(tag("工作"));
    editor.add(tag("发票"));
    editor.add(tag("新"));
    editor.input = "工".to_owned();

    assert_eq!(
        editor.tags(),
        [
            EditedTag {
                tag: tag("发票"),
                presence: TagPresence::All
            },
            EditedTag {
                tag: tag("新"),
                presence: TagPresence::All
            },
        ]
    );
    assert_eq!(editor.suggestions(), [&tag("工作"), &tag("工作室")]);
    assert_eq!(
        editor.change(),
        TagChange {
            add: vec![tag("发票"), tag("新")],
            remove: vec![tag("工作")],
        }
    );
    // 加了又去掉的新标签不算改动。
    editor.remove(tag("新"));
    assert_eq!(editor.change().add, [tag("发票")]);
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

    assert_eq!(names_on(&first), ["工作"]);
    assert_eq!(names_on(&second), ["工作"]);
    assert!(browser.user_config.tag_colors.has_color(&tag("工作")));
    drop(directory);
}

/// 编辑对话框：新加的标签按顺序拿一个颜色，「完成」时写进文件、颜色存进设置。
#[tokio::test]
async fn the_editor_writes_new_tags_and_remembers_their_colors() {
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
    assert_eq!(editor.colors.color_of(&tag("发票")), TagColor::Red);

    let confirmed = browser.update(Message::Tags(TagMessage::EditorConfirmed));
    drive(&mut browser, confirmed).await;

    assert!(browser.tag_editor.is_none());
    assert_eq!(names_on(&first), ["工作", "发票"]);
    assert_eq!(
        browser.user_config.tag_colors.color_of(&tag("发票")),
        TagColor::Red
    );
    drop(directory);
}

#[tokio::test]
async fn a_change_that_fails_says_why_per_reason() {
    let (directory, first, _) = two_files();
    let missing = directory.path().join("gone.txt");
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());

    let written = write_tags_command(
        vec![first.clone(), missing],
        TagChange {
            add: vec![tag("发票")],
            remove: Vec::new(),
        },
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

    drop(
        browser.update(Message::Tags(TagMessage::KnownTagsChanged(vec![
            "发票".to_owned(),
            "工作".to_owned(),
        ]))),
    );
    assert_eq!(browser.known_tags, [tag("发票"), tag("工作")]);

    drop(browser.update(Message::Tags(TagMessage::SidebarTagOpened(tag("工作")))));
    let search = browser.active_search().expect("the search page is open");
    assert_eq!(search.filters.required_tags, ["工作"]);
    assert!(search.input.is_empty());
}

#[test]
fn tag_filters_are_read_from_the_find_box() {
    let found = crate::super_box::read_find_query("报告 标签:工作,发票 tag:旅行").unwrap();
    assert_eq!(found.terms, "报告");
    assert_eq!(found.search_filters.required_tags, ["工作", "发票", "旅行"]);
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
            .and_then(|entry| entry.tags().map(<[TagName]>::to_vec))
    };

    assert_eq!(tags_of(&browser, &first), Some(vec![tag("工作")]));
    assert_eq!(tags_of(&browser, &second), Some(Vec::new()));
    let shown = browser.tab().entries.clone();
    let scope = crate::thumbnail_cache::ThumbnailScope::PaneLocation {
        pane_id: browser.active_pane_id().key(),
        location: crate::model::LocationKey::Directory(root.clone()),
    };
    browser.entry_tag_reads.want(scope, &shown);
    assert!(browser.entry_tag_reads.take_resting(|_| false).is_empty());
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
            .and_then(|entry| entry.tags().map(<[TagName]>::to_vec))
    };
    assert_eq!(tags_of_first(&browser), None);

    let resting = browser.update(Message::ListScrolled(
        pane,
        0.0,
        iced::Rectangle::with_size(iced::Size::new(800.0, 600.0)),
        bennu_theme::scroll_report::ScrollMotion::Resting,
    ));
    drive(&mut browser, resting).await;

    assert_eq!(tags_of_first(&browser), Some(vec![tag("工作")]));
    drop(directory);
}
