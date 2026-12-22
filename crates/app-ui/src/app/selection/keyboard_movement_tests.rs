use file_core::{DirectoryEntry, EntryMetadata, FileKind};

use super::*;
use crate::config;
use crate::model::{BrowserLocation, ExpandedDirectory};

fn entry(index: usize) -> DirectoryEntry {
    DirectoryEntry::new(
        PathBuf::from(format!("/workspace/{index}.txt")),
        FileKind::File,
        EntryMetadata::default(),
        false,
    )
}

fn expanded_directory(entries: Vec<DirectoryEntry>, animation_progress: f32) -> ExpandedDirectory {
    ExpandedDirectory {
        entries: entries.into(),
        listing_source: None,
        status: ExpandedDirectoryStatus::Loaded,
        is_expanded: true,
        is_collapsing: false,
        animation_progress,
        load_generation: 0,
        load_cancel: None,
        directory_order_phase: crate::model::DirectoryOrderPhase::Ready {
            field: file_core::SortField::Name,
            direction: file_core::SortDirection::Ascending,
        },
    }
}

#[test]
fn keyboard_parent_column_from_archive_inner_returns_to_archive_root() {
    // 包根在文件系统中是文件:从包内栏按 ← 必须能回到包根栏,
    // 与普通目录栏行为一致。
    let archive = PathBuf::from("/workspace/bundle.zip");
    let inner = archive.join("inner");
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/workspace"));
    browser.tab_mut().choose_view_mode(BrowserViewMode::Columns);
    browser.tab_mut().entries = vec![DirectoryEntry::new(
        archive.clone(),
        FileKind::File,
        EntryMetadata::default(),
        false,
    )]
    .into();
    browser.tab_mut().expanded_directories.insert(
        archive.clone(),
        expanded_directory(
            vec![DirectoryEntry::new(
                inner.clone(),
                FileKind::Directory,
                EntryMetadata::default(),
                false,
            )],
            1.0,
        ),
    );
    browser.tab_mut().deepest_open_column_directory = Some(inner.clone());
    browser.select_path(inner.clone());

    drop(browser.move_file_selection_to_parent_column());

    assert_eq!(browser.tab().selected.as_deref(), Some(archive.as_path()));
}

/// 一行几个只有画着的列表知道：移动键都交给它。分栏里左右是换一栏，状态机自己走。
#[test]
fn cursor_moves_are_left_to_the_list_on_screen() {
    use futures::StreamExt;

    for (view_mode, step) in [
        (BrowserViewMode::List, MoveStep::Down),
        (BrowserViewMode::Icons, MoveStep::Right),
        (BrowserViewMode::Columns, MoveStep::PageDown),
    ] {
        let mut browser = browser_with_entries(view_mode, 3);
        let movement = SelectionMove::extend(step);
        let asked = browser
            .move_file_selection(movement)
            .into_stream()
            .expect("要交给窗口");
        let first = futures::executor::block_on(asked.into_future()).0;
        assert!(matches!(
            first,
            Some(crate::task::Action::Request(UiRequest::MoveInFiles(asked))) if asked == movement
        ));
    }
}

fn browser_with_entries(view_mode: BrowserViewMode, count: usize) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/workspace"));
    browser.tab_mut().choose_view_mode(view_mode);
    browser.tab_mut().entries = (0..count).map(entry).collect::<Vec<_>>().into();
    browser
}

fn selected_index(browser: &FileBrowser) -> Option<usize> {
    let selected = browser.tab().selected.as_deref()?;
    browser
        .tab()
        .entries
        .iter()
        .position(|entry| entry.path() == selected)
}

fn selected_indices(browser: &FileBrowser) -> Vec<usize> {
    let mut indices = browser
        .tab()
        .entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| browser.tab().selected_paths.contains(entry.path()))
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    indices.sort_unstable();
    indices
}

#[test]
fn escape_clears_the_selection_only_when_nothing_else_is_open() {
    let mut browser = browser_with_entries(BrowserViewMode::List, 3);
    browser.select_path(browser.tab().entries[1].path().to_path_buf());
    browser.operation_queue.open_panel();

    drop(browser.handle_escape_shortcut());
    assert!(!browser.operation_queue.is_panel_open());
    assert_eq!(selected_index(&browser), Some(1));

    drop(browser.handle_escape_shortcut());
    assert!(browser.tab().selected.is_none());
    assert!(browser.tab().selected_paths.is_empty());
}

#[test]
fn invert_selection_flips_the_select_all_scope() {
    let mut browser = browser_with_entries(BrowserViewMode::List, 4);
    browser.select_path(browser.tab().entries[1].path().to_path_buf());

    drop(browser.invert_selection_in_file_selection_scope());
    assert_eq!(selected_indices(&browser), [0, 2, 3]);

    drop(browser.invert_selection_in_file_selection_scope());
    assert_eq!(selected_indices(&browser), [1]);
}

fn named_entry(name: &str, kind: FileKind) -> DirectoryEntry {
    DirectoryEntry::new(
        PathBuf::from("/workspace").join(name),
        kind,
        EntryMetadata::default(),
        false,
    )
}

fn browser_with_names(view_mode: BrowserViewMode, names: &[&str]) -> FileBrowser {
    let mut browser = browser_with_entries(view_mode, 0);
    browser.tab_mut().entries = names
        .iter()
        .map(|name| named_entry(name, FileKind::File))
        .collect::<Vec<_>>()
        .into();
    browser
}

fn selected_name(browser: &FileBrowser) -> Option<String> {
    browser
        .tab()
        .selected
        .as_ref()
        .and_then(|path| path.file_name())
        .map(|name| name.to_string_lossy().into_owned())
}

fn type_text(browser: &mut FileBrowser, typed: &str) {
    for character in typed.chars() {
        drop(browser.jump_to_typed_name(character));
    }
}

#[test]
fn typing_jumps_to_the_first_name_starting_with_it() {
    let mut browser = browser_with_names(
        BrowserViewMode::List,
        &["apple.txt", "notes.txt", "report.pdf", "readme.md"],
    );
    type_text(&mut browser, "re");
    assert_eq!(selected_name(&browser).as_deref(), Some("report.pdf"));
    type_text(&mut browser, "a");
    assert_eq!(selected_name(&browser).as_deref(), Some("readme.md"));
    assert_eq!(browser.type_ahead.typed(), "rea");

    // 没有匹配就不动，缓冲留着（可能还没打完）。
    type_text(&mut browser, "z");
    assert_eq!(selected_name(&browser).as_deref(), Some("readme.md"));
}

#[test]
fn typing_the_same_letter_again_cycles_through_its_names() {
    let mut browser = browser_with_names(
        BrowserViewMode::List,
        &["apple.txt", "notes.txt", "april.txt", "avocado.txt"],
    );
    type_text(&mut browser, "a");
    assert_eq!(selected_name(&browser).as_deref(), Some("apple.txt"));
    type_text(&mut browser, "a");
    assert_eq!(selected_name(&browser).as_deref(), Some("april.txt"));
    type_text(&mut browser, "aa");
    assert_eq!(selected_name(&browser).as_deref(), Some("apple.txt"));
}

#[test]
fn typing_pinyin_initials_finds_chinese_names() {
    let mut browser = browser_with_names(BrowserViewMode::Icons, &["文档", "下载", "音乐"]);
    type_text(&mut browser, "xz");
    assert_eq!(selected_name(&browser).as_deref(), Some("下载"));
}

#[test]
fn typing_in_columns_stays_in_the_current_column() {
    let mut browser = browser_with_entries(BrowserViewMode::Columns, 0);
    let projects = PathBuf::from("/workspace/projects");
    browser.tab_mut().entries = vec![
        named_entry("projects", FileKind::Directory),
        named_entry("zebra.txt", FileKind::File),
    ]
    .into();
    browser.tab_mut().expanded_directories.insert(
        projects.clone(),
        expanded_directory(
            vec![
                DirectoryEntry::new(
                    projects.join("alpha"),
                    FileKind::File,
                    EntryMetadata::default(),
                    false,
                ),
                DirectoryEntry::new(
                    projects.join("zulu"),
                    FileKind::File,
                    EntryMetadata::default(),
                    false,
                ),
            ],
            1.0,
        ),
    );
    browser.tab_mut().deepest_open_column_directory = Some(projects.clone());
    browser.select_path(projects.join("alpha"));
    browser.focused_column_directory = Some(projects.clone());

    type_text(&mut browser, "z");
    assert_eq!(browser.tab().selected, Some(projects.join("zulu")));
}

#[test]
fn escape_clears_what_was_typed_before_the_selection() {
    let mut browser = browser_with_names(BrowserViewMode::List, &["apple.txt", "notes.txt"]);
    type_text(&mut browser, "n");
    assert_eq!(selected_name(&browser).as_deref(), Some("notes.txt"));

    drop(browser.handle_escape_shortcut());
    assert_eq!(browser.type_ahead.typed(), "");
    assert_eq!(selected_name(&browser).as_deref(), Some("notes.txt"));

    drop(browser.handle_escape_shortcut());
    assert!(browser.tab().selected.is_none());
}
