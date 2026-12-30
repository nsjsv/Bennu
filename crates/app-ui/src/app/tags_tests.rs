use std::path::Path;

use super::*;
use crate::app::task_driving_tests::drive;
use crate::model::BrowserLocation;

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
    browser.system_focused_window = Some(bennu_ui_types::window::Id::unique());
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
    let blue_work = tag("工作", TagColor::Blue);
    for (clicked, edit) in [
        (&red_work, TagEdit::Remove(red_work.clone())),
        (&gray("发票"), TagEdit::Add(gray("发票"))),
        (&blue_work, TagEdit::Add(blue_work.clone())),
    ] {
        assert_eq!(both.toggle_edit(clicked.clone()), edit);
    }
}

/// 打开对着 `files` 的「标签…」浮窗，读好它们的标签。
async fn editing(files: &[&PathBuf]) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    let files = files.iter().copied().cloned().collect();
    let opened = browser.update(Message::Tags(TagMessage::EditorRequested(files)));
    drive(&mut browser, opened).await;
    browser
}

/// 在浮窗里做一件事，等它写完。
async fn edit(browser: &mut FileBrowser, message: TagEditorMessage) {
    let edited = browser.update(Message::Tags(TagMessage::Editor(message)));
    drive(browser, edited).await;
}

async fn type_in(browser: &mut FileBrowser, input: &str) {
    edit(browser, TagEditorMessage::InputChanged(input.to_owned())).await;
}

fn editor(browser: &FileBrowser) -> &TagEditorState {
    browser.tag_editor.as_ref().expect("浮窗开着")
}

/// 列着的各行，新建的前面带「+」。
fn row_names(editor: &TagEditorState) -> Vec<String> {
    let named = |row: &TagEditorRow| match row {
        TagEditorRow::Known(tag) => tag.name.as_str().to_owned(),
        TagEditorRow::New(tag) => format!("+{}", tag.name.as_str()),
    };
    editor.rows().iter().map(named).collect()
}

/// 点一下就写进文件，浮窗不关；全都有时再点是去掉。没有就新建，记进清单，拿一个还没人用的颜色。
#[tokio::test]
async fn pressing_a_row_writes_at_once_and_a_new_name_is_made() {
    let (directory, first, second) = two_files();
    let mut browser = editing(&[&first, &second]).await;
    let work = TagEditorRow::Known(gray("工作"));

    edit(&mut browser, TagEditorMessage::RowPressed(work.clone())).await;
    assert_eq!(names_on(&second), ["工作"]);
    edit(&mut browser, TagEditorMessage::RowPressed(work)).await;
    assert_eq!((names_on(&first), names_on(&second)), (vec![], vec![]));

    type_in(&mut browser, " 发票 ").await;
    assert_eq!(row_names(editor(&browser)), ["+发票"]);
    edit(&mut browser, TagEditorMessage::ColorPicked(TagColor::Blue)).await;
    assert_eq!(editor(&browser).new_color(), Some(TagColor::Blue));
    edit(&mut browser, TagEditorMessage::HighlightedPressed).await;
    let invoice = tag("发票", TagColor::Blue);
    assert_eq!(tags_on(&first), [invoice.clone()]);
    assert!(browser.all_tags.contains(&invoice), "新建的在清单里");
    assert!(editor(&browser).input.is_empty(), "框里空了，接着打下一个");

    edit(&mut browser, TagEditorMessage::TagRemoved(invoice.clone())).await;
    assert_eq!(tags_on(&second), []);
    assert!(browser.all_tags.contains(&invoice), "没有文件带着也还在");
    drop(directory);
}

/// 打字就找，看每一层；正好叫这个的最前，有一层以它开头的其次。已有的名字不新建，除非挑了别的颜色。
#[tokio::test]
async fn typing_finds_tags_by_any_level_and_offers_what_is_missing() {
    let (directory, first, _) = two_files();
    let mut browser = editing(&[&first]).await;
    for name in ["旧发票", "工作/发票", "发票"] {
        drop(browser.keep_new_tag(gray(name)));
    }

    type_in(&mut browser, "发票").await;
    assert_eq!(row_names(editor(&browser)), ["发票", "工作/发票", "旧发票"]);
    edit(
        &mut browser,
        TagEditorMessage::HighlightMoved { down: false },
    )
    .await;
    assert_eq!(editor(&browser).highlighted, 2, "往上绕到最后一行");

    edit(&mut browser, TagEditorMessage::ColorPicked(TagColor::Red)).await;
    assert_eq!(row_names(editor(&browser))[..2], ["+发票", "发票"]);
    drop(directory);
}

/// 打逗号（中英文都算）就把逗号前的加上，框里只留后面的；空段跳过；一段不行就停住报错，框里的字原样留着。
#[tokio::test]
async fn commas_in_the_input_add_each_name_before_them() {
    let (directory, _, second) = two_files();
    let mut browser = editing(&[&second]).await;

    type_in(&mut browser, "工作，, 发票,合").await;
    assert_eq!(names_on(&second), ["工作", "发票"]);
    assert_eq!(editor(&browser).input, "合");
    assert!(editor(&browser).input_error.is_none());

    let bad = format!("{},同", "长".repeat(100));
    type_in(&mut browser, &bad).await;
    assert!(editor(&browser).input_error.is_some());
    assert_eq!(editor(&browser).input, bad);
    assert_eq!(names_on(&second), ["工作", "发票"]);
    drop(directory);
}

/// 连着改两次、第二次来时第一次还没写完：排着写，谁也不冲掉谁，两次都能一步步撤销。
#[tokio::test]
async fn two_changes_in_a_row_both_land_and_undo_one_by_one() {
    let (directory, first, _) = two_files();
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    let add = |browser: &mut FileBrowser, name: &str| {
        browser.edit_tags([first.clone()].into(), vec![TagEdit::Add(gray(name))])
    };

    let both = [add(&mut browser, "发票"), add(&mut browser, "合同")];
    drive(&mut browser, Task::batch(both)).await;
    assert_eq!(names_on(&first), ["工作", "发票", "合同"]);

    for left in [vec!["工作", "发票"], vec!["工作"]] {
        let undone = browser.update(Message::UndoFileOperations(1));
        drive(&mut browser, undone).await;
        assert_eq!(names_on(&first), left);
    }
    drop(directory);
}

/// 有的文件没改成：改得成的改了，没改成的说为什么。
#[tokio::test]
async fn a_change_that_fails_says_why() {
    let (directory, first, _) = two_files();
    let missing = directory.path().join("gone.txt");
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());

    let edits = vec![TagEdit::Add(gray("发票"))];
    let written = browser.edit_tags([first.clone(), missing].into(), edits);
    drive(&mut browser, written).await;

    assert_eq!(names_on(&first), ["工作", "发票"]);
    let shown = browser.current_error().expect("the failure is told");
    assert!(shown.contains("no longer exists"), "{shown}");
}

/// 索引里有这几个标签的浏览器。
fn knowing(tags: &[Tag]) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(std::env::temp_dir());
    let known = KnownTags {
        tags: tags.to_vec(),
        ..Default::default()
    };
    drop(browser.update(Message::Tags(TagMessage::KnownTagsChanged(known))));
    browser
}

fn whole(name: &str) -> TagBranch {
    TagBranch {
        name: TagName::parse(name).unwrap(),
        color: None,
    }
}

/// 整支改名：文件上的、下层的、设置里记着的一起换；撤销一起换回来。
#[tokio::test]
async fn renaming_a_branch_changes_files_and_settings_and_undoes_as_one() {
    let (directory, first, second) = two_files();
    set_tags(&second, "工作/发票");
    let mut browser = knowing(&[gray("工作"), gray("工作/发票")]);
    browser.user_config.smart_folders = vec!["报告 标签:工作".to_owned()];
    let renamed = TagBranchEdit::Rename {
        branch: whole("工作"),
        to: TagName::parse("公司").unwrap(),
    };
    let settings = |browser: &FileBrowser| browser.user_config.smart_folders[0].clone();

    let found = TagMessage::BranchFilesFound {
        edit: renamed,
        found: Ok(vec![first.clone(), second.clone()]),
    };
    let done = browser.update(Message::Tags(found));
    drive(&mut browser, done).await;
    assert_eq!(names_on(&first), ["公司"]);
    assert_eq!(names_on(&second), ["公司/发票"]);
    assert_eq!(settings(&browser), "报告 标签:公司");

    let undone = browser.update(Message::UndoFileOperations(1));
    drive(&mut browser, undone).await;
    assert_eq!(names_on(&first), ["工作"]);
    assert_eq!(names_on(&second), ["工作/发票"]);
    assert_eq!(settings(&browser), "报告 标签:工作");
    drop(directory);
}

/// 就地打名字：重名的留在框里说清楚；新建的挑了别的颜色才算要第二个。改名和不跟着走的撞上也不行，颜色不同也一样：两个都
/// 带着的文件上只记得下一个。只改大小写不算撞上自己的另一种颜色。
#[test]
fn a_name_already_taken_stays_in_the_field_with_the_reason() {
    let mut browser = knowing(&[gray("工作"), gray("发票")]);
    let say = |browser: &mut FileBrowser, message: TagMessage| {
        drop(browser.update(Message::Tags(message)));
        browser
            .tag_naming
            .as_ref()
            .map(|naming| naming.error.is_some())
    };
    let side = TagSurface::Sidebar;

    let new = TagNamingTarget::New { under: None };
    say(&mut browser, TagMessage::NamingStarted(side, new));
    say(
        &mut browser,
        TagMessage::NamingInputChanged("工作".to_owned()),
    );
    assert_eq!(say(&mut browser, TagMessage::NamingSubmitted), Some(true));
    say(&mut browser, TagMessage::NamingColorPicked(TagColor::Blue));
    assert_eq!(say(&mut browser, TagMessage::NamingSubmitted), None);
    assert!(browser.all_tags.contains(&tag("工作", TagColor::Blue)));

    let invoice = TagNamingTarget::Rename(whole("发票"));
    say(&mut browser, TagMessage::NamingStarted(side, invoice));
    say(
        &mut browser,
        TagMessage::NamingInputChanged("工作".to_owned()),
    );
    assert_eq!(say(&mut browser, TagMessage::NamingSubmitted), Some(true));

    let mut browser = knowing(&[
        tag("Work", TagColor::Red),
        tag("Work", TagColor::Blue),
        tag("Draft", TagColor::Yellow),
    ]);
    let blue = TagBranch {
        color: Some(TagColor::Blue),
        ..whole("Work")
    };
    for (branch, input, taken) in [(whole("Draft"), "Work", Some(true)), (blue, "WORK", None)] {
        let target = TagNamingTarget::Rename(branch);
        say(&mut browser, TagMessage::NamingStarted(side, target));
        say(
            &mut browser,
            TagMessage::NamingInputChanged(input.to_owned()),
        );
        assert_eq!(
            say(&mut browser, TagMessage::NamingSubmitted),
            taken,
            "{input}"
        );
    }
}

/// 点别处照打好的办；这时已经在给另一个打名字了，说的是原来那个，不管现在这个。
#[test]
fn leaving_one_name_does_not_close_the_next() {
    let mut browser = knowing(&[]);
    let new = TagNamingTarget::New { under: None };
    let below = TagNamingTarget::New {
        under: Some(TagName::parse("公司").unwrap()),
    };
    let settings = TagSurface::Settings;
    for message in [
        TagMessage::NamingStarted(settings, new.clone()),
        TagMessage::NamingInputChanged("公司".to_owned()),
        TagMessage::NamingStarted(settings, below.clone()),
        TagMessage::NamingLeft(new),
    ] {
        drop(browser.update(Message::Tags(message)));
    }
    let made = browser.all_tags.iter();
    assert_eq!(made.filter(|tag| tag.name.as_str() == "公司").count(), 1);
    assert_eq!(browser.tag_naming.as_ref().unwrap().target, below);
}

/// 标签能放到哪些标签下面：不能放进自己这一支、本来就在的地方，也不能和那里的重名。
#[test]
fn a_tag_goes_under_another_unless_it_is_already_there_or_clashes() {
    let names = ["工作", "工作/发票", "发票", "旅行"];
    let mut browser = knowing(&names.map(gray));
    let can = |browser: &FileBrowser, dragged: &str, above: Option<&str>| {
        let above = above.map(|name| TagName::parse(name).unwrap());
        browser.tag_can_go_under(&whole(dragged), above.as_ref())
    };
    assert!(can(&browser, "旅行", Some("工作")));
    assert!(can(&browser, "工作/发票", Some("旅行")));
    assert!(!can(&browser, "发票", Some("工作")), "那里已经有一个");
    assert!(!can(&browser, "工作/发票", None), "最上层已经有一个");
    assert!(!can(&browser, "工作/发票", Some("工作")), "本来就在那里");
    assert!(!can(&browser, "工作", Some("工作/发票")), "是它自己的下层");

    browser.user_config.search_index_enabled = false;
    assert!(!can(&browser, "旅行", Some("工作")), "找不到带着它的文件");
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
    let mut browser = knowing(&[tag("工作", TagColor::Red), tag("工作", TagColor::Blue)]);
    let rows = browser.tag_tree.listed();
    let rows: Vec<_> = rows.filter(|row| row.key == "工作").collect();
    assert_eq!(rows.len(), 1, "one name in two colors is one row");

    let filter = row_filter(rows[0]);
    drop(browser.update(Message::Tags(TagMessage::SidebarTagOpened(filter))));
    let work = file_search::TagFilters::from(any_color("工作"));
    let search = browser.active_search().expect("the search page is open");
    assert_eq!(search.filters.tags, work);
    assert!(search.input.is_empty());
    let query = search
        .run
        .active_query
        .as_ref()
        .expect("the tag alone is searched, not left waiting for words");
    assert_eq!(query.terms, "");
    assert_eq!(query.filters.tags, work);
}

/// 正按标签看着时：Ctrl+点加进来，再点拿掉；文件上面那一条换「且」「或」、不要哪个。不按 Ctrl 换成只按这一个找。
#[test]
fn the_tags_in_use_are_added_to_joined_and_left_out_in_place() {
    use crate::search_filter_labels::tags_label;
    let mut browser = knowing(&[]);
    let say = |browser: &mut FileBrowser, message: Message| {
        drop(browser.update(message));
        let search = browser.active_search().expect("开着搜索");
        tags_label(&search.filters.tags).expect("还按标签找着")
    };
    let open = |name: &str| Message::Tags(TagMessage::SidebarTagOpened(any_color(name)));
    let pick = |name: &str| Message::SearchTagToggled(any_color(name));

    assert_eq!(say(&mut browser, open("a")), "a");
    browser.keyboard_modifiers = bennu_ui_types::keyboard::Modifiers::CTRL;
    assert_eq!(say(&mut browser, open("b")), "a and b");
    assert_eq!(say(&mut browser, open("b")), "a");
    browser.keyboard_modifiers = Default::default();

    for (message, tags) in [
        (pick("b"), "a and b"),
        (Message::Tags(TagMessage::TagJoinTurned), "a or b"),
        (pick("c"), "a or b or c"),
        (
            Message::Tags(TagMessage::TagExcluded(any_color("c"))),
            "a or b, not c",
        ),
        (pick("c"), "a or b"),
        (pick("a"), "b"),
        (open("d"), "d"),
    ] {
        assert_eq!(say(&mut browser, message), tags);
    }
}

/// 有下层的行默认收着；点箭头展开，再点收起。没勾选的只在「所有标签」一页里。
#[test]
fn sidebar_tags_fold_and_the_unticked_ones_are_only_on_the_page_of_all() {
    let mut browser = knowing(&[gray("工作"), tag("工作/发票", TagColor::Blue)]);
    let say = |browser: &mut FileBrowser, message: TagMessage| {
        drop(browser.update(Message::Tags(message)));
        let tree = &browser.tag_tree;
        let mine = |row: &&bennu_sidebar::TagTreeRow| row.key.starts_with("工作");
        let label = |row: &bennu_sidebar::TagTreeRow| row.label.clone();
        let listed: Vec<_> = tree.listed().filter(mine).map(label).collect();
        let all: Vec<_> = tree.rows().iter().filter(mine).map(label).collect();
        [listed, all]
    };
    let fold = || TagMessage::FoldToggled("工作".to_owned());
    let ticked = |shown| TagMessage::ShownInSidebar("工作".to_owned(), shown);

    let (none, both) = (&[][..] as &[&str], &["工作", "发票"][..]);
    assert_eq!(say(&mut browser, fold()), [both, both]);
    assert_eq!(say(&mut browser, ticked(false)), [none, both]);
    assert_eq!(say(&mut browser, fold()), [none, &["工作"]]);
    assert_eq!(say(&mut browser, ticked(true)), [["工作"], ["工作"]]);
}

/// 设置里拖着换先后：同一层的换，侧栏跟着；拖出自己上层的回到它下面。
#[test]
fn dragging_a_tag_in_settings_changes_the_order_everywhere() {
    let mut browser = knowing(&["甲", "甲/一", "乙", "丙"].map(gray));
    browser.user_config.tag_list = Default::default();
    browser.relist_tags();
    let mut moved = |from: &str, to: usize| {
        let names = |browser: &FileBrowser| -> Vec<String> {
            let tags = browser.all_tags.iter();
            tags.map(|tag| tag.name.as_str().to_owned()).collect()
        };
        let from = names(&browser).iter().position(|name| name == from);
        let mut shown = browser.all_tags.clone();
        let dragged = shown.remove(from.expect("列着"));
        shown.insert(to, dragged);
        let message = TagMessage::Arranged(shown);
        drop(browser.update(Message::Tags(message)));
        let side = browser.tag_tree.listed();
        let side: Vec<_> = side.map(|row| row.label.clone()).collect();
        (names(&browser).join(" "), side.join(" "))
    };
    assert_eq!(moved("丙", 0).0.split(' ').next(), Some("丙"));
    let (all, side) = moved("甲", 0);
    assert!(all.starts_with("甲 甲/一 丙"), "{all}");
    assert!(side.starts_with("甲 丙"), "{side}");
    let (all, _) = moved("甲/一", 3);
    assert!(all.starts_with("甲 甲/一 "), "{all}");
}

#[test]
fn tag_filters_are_read_from_the_find_box() {
    let found = crate::super_box::read_find_query("报告 标签:工作,发票 tag:旅行").unwrap();
    assert_eq!(found.terms, "报告");
    assert_eq!(
        found.search_filters.tags.wanted,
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
    assert!(browser
        .entry_attribute_reads
        .take_resting(|_| false)
        .is_empty());
    drop(directory);
}

/// 滚动中一闪而过的行不读标签，停下来才读停住时看得见的。
#[tokio::test]
async fn tags_are_read_once_the_view_stops_scrolling() {
    let (directory, first, _) = two_files();
    let root = first.parent().unwrap().to_path_buf();
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(root.clone());
    browser.system_focused_window = Some(bennu_ui_types::window::Id::unique());
    let pane = browser.active_pane_id();
    let moving = browser.update(Message::ListScrolled(
        pane,
        0.0,
        bennu_ui_types::Rectangle::with_size(bennu_ui_types::Size::new(800.0, 600.0)),
        tondo_ui::ScrollMotion::Moving,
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
        bennu_ui_types::Rectangle::with_size(bennu_ui_types::Size::new(800.0, 600.0)),
        tondo_ui::ScrollMotion::Resting,
    ));
    drive(&mut browser, resting).await;

    assert_eq!(tags_of_first(&browser), Some(vec![gray("工作")]));
    drop(directory);
}

/// 点标签像进了一个文件夹：后退回得来，哪儿都去得了（回收站里也是），不算用户挑过搜索范围。
#[test]
fn a_tag_is_a_place_to_go_to_and_come_back_from() {
    let mut browser = knowing(&[]);
    let start = PathBuf::from("/files");
    browser.tab_mut().location = BrowserLocation::Directory(start.clone());
    let title = |browser: &FileBrowser| crate::view::tab_title(&browser.tab().location).1;
    let open = |name: &str| Message::Tags(TagMessage::SidebarTagOpened(any_color(name)));

    drop(browser.update(open("工作")));
    assert_eq!(title(&browser), "工作");
    drop(browser.update(open("旅行")));
    assert_eq!(title(&browser), "旅行");
    assert!(!browser.shows_search_filters(), "不像在搜索");
    assert_eq!(browser.user_config.last_search_scope, None);
    drop(browser.navigate_back());
    assert_eq!(title(&browser), "工作");
    assert!(!browser.shows_search_filters(), "回来还是标签那一页");
    drop(browser.navigate_back());
    assert_eq!(title(&browser), "files");
    drop(browser.navigate_forward());
    assert_eq!(title(&browser), "工作");
    drop(browser.update(Message::SearchWorkspaceClosed));
    assert_eq!(browser.tab().current_directory(), Some(start.as_path()));

    browser.tab_mut().location = BrowserLocation::Trash;
    drop(browser.update(open("旅行")));
    assert_eq!(title(&browser), "旅行");
}

/// 「所有标签」：正看着一个标签时东西不换，只是多出那一列；在那一列里换着点还在这一页，后退一下就离开。
#[test]
fn the_page_of_all_tags_keeps_what_is_shown_and_changes_it_in_place() {
    let mut browser = knowing(&[]);
    browser.tab_mut().location = BrowserLocation::Directory("/files".into());
    let say = |browser: &mut FileBrowser, message: Message| {
        drop(browser.update(message));
        let search = browser.active_search().expect("还在标签里");
        let shown = search.filters.tags.only().map(|tag| tag.name.clone());
        (search.tags_view(), shown, search.session_id())
    };
    let tags = Message::Tags;
    let open = |name: &str| tags(TagMessage::SidebarTagOpened(any_color(name)));
    let pick = |name: &str| tags(TagMessage::PageTagPicked(any_color(name)));

    let (view, _, at) = say(&mut browser, open("工作"));
    assert_eq!(view, Some(TagsView::One));
    let work = Some("工作".to_owned());
    let listed = say(&mut browser, tags(TagMessage::AllTagsOpened));
    assert_eq!(listed, (Some(TagsView::All), work.clone(), at));
    let trip = Some("旅行".to_owned());
    let picked = say(&mut browser, pick("旅行"));
    assert_eq!(picked, (Some(TagsView::All), trip.clone(), at));
    // 侧栏里点正看着的这个：那一列收起，东西不换。
    let alone = say(&mut browser, open("旅行"));
    assert_eq!(alone, (Some(TagsView::One), trip, at));
    drop(browser.navigate_back());
    assert!(browser.active_search().is_none(), "一步就回到了文件夹");

    let (view, shown, _) = say(&mut browser, tags(TagMessage::AllTagsOpened));
    assert_eq!((view, shown), (Some(TagsView::All), None));
    let nothing = crate::formatting::empty_location(&browser.tab().location).into_text();
    assert_eq!(nothing, "Pick a tag to see what has it");
}

/// 在标签里找：光标进了搜索框才有筛选条；关掉先回到整个标签，再关才离开。去掉筛选不会把标签也去掉。
#[test]
fn searching_within_a_tag_gives_way_to_the_whole_tag_again() {
    let mut browser = knowing(&[]);
    browser.tab_mut().location = BrowserLocation::Directory("/files".into());
    let work = file_search::TagFilters::from(any_color("工作"));
    let open = TagMessage::SidebarTagOpened(any_color("工作"));
    drop(browser.update(Message::Tags(open)));

    drop(browser.update(Message::SearchInputFocusChanged(true)));
    assert!(browser.shows_search_filters());
    drop(browser.update(Message::SearchInputChanged("报告".to_owned())));
    let images = crate::model::SearchEntryTypePreset::Images;
    drop(browser.toggle_search_entry_type(images));
    assert!(browser.active_search().unwrap().is_filtered());
    drop(browser.update(Message::SearchFiltersReset));
    let search = browser.active_search().unwrap();
    assert!(!search.is_filtered());
    assert_eq!((&*search.input, &search.filters.tags), ("报告", &work));

    drop(browser.update(Message::SearchWorkspaceClosed));
    let search = browser.active_search().expect("还在标签里");
    assert_eq!((&*search.input, &search.filters.tags), ("", &work));
    assert!(!browser.shows_search_filters());
    drop(browser.update(Message::SearchWorkspaceClosed));
    assert!(browser.active_search().is_none());
}

/// 点「标签」收起整组，记着；收着时点「+」先展开，不然打名字的框不知道在哪。
#[test]
fn naming_a_tag_opens_the_folded_section_again() {
    let mut browser = knowing(&[]);
    let mut say = |message: Message| {
        drop(browser.update(message));
        let folded = &browser.user_config.sidebar_folded;
        folded.contains(bennu_sidebar::SidebarSection::Tags)
    };
    let new = |surface| {
        let target = TagNamingTarget::New { under: None };
        Message::Tags(TagMessage::NamingStarted(surface, target))
    };
    assert!(say(Message::SidebarSectionFoldToggled(
        bennu_sidebar::SidebarSection::Tags
    )));
    assert!(say(new(TagSurface::Page)), "那一列里新建，侧栏不动");
    assert!(!say(new(TagSurface::Sidebar)));
}

/// 右键菜单一打开就去读选中项的标签：读到了常用的那一排圆点里，都有的打勾、部分有的画横；点一下写进文件。
#[tokio::test]
async fn the_menu_marks_the_tags_the_selection_has() {
    use crate::context_menu_rows::MenuRowKind;

    let (directory, first, second) = two_files();
    let root = directory.path().canonicalize().unwrap();
    let mut browser = browser_listing(&root).await;
    browser.user_config.tag_list = Default::default();
    drop(browser.update(Message::Tags(TagMessage::FavoriteToggled(gray("工作")))));
    let marks = |browser: &FileBrowser| -> Vec<(Tag, TagPresence)> {
        let rows = browser.list_menu_rows(None).into_iter();
        let mut dots = rows.filter_map(|row| match row.kind {
            MenuRowKind::TagDots(dots) => Some(dots),
            MenuRowKind::Action(_)
            | MenuRowKind::Toggle { .. }
            | MenuRowKind::Submenu { .. }
            | MenuRowKind::Buttons { .. }
            | MenuRowKind::Note => None,
        });
        dots.next().expect("有一排圆点")
    };

    for (selected, mark) in [
        (vec![&first], TagPresence::All),
        (vec![&first, &second], TagPresence::Some),
    ] {
        let selected = selected.into_iter().cloned().collect();
        browser.tab_mut().selected_paths.replace(selected);
        let opened = browser.update(Message::FileMenuOpened);
        drive(&mut browser, opened).await;
        assert_eq!(marks(&browser), [(gray("工作"), mark)]);
    }

    let toggled = browser.update(Message::Tags(TagMessage::MenuTagToggled(gray("工作"))));
    assert_eq!(marks(&browser), [(gray("工作"), TagPresence::All)]);
    drive(&mut browser, toggled).await;
    assert_eq!(names_on(&second), ["工作"]);
}
