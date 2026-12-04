// 根目录分组接入的单元测试:与实现分文件以守住单文件 800 行约束。
// 覆盖:组头行高计入虚拟范围/内容高/reveal 纵向界、组头断开选中连排、
// 目录(含目录占位)置顶、
// 分组关闭(None)回归保护、大小维度未知尺寸归最末兜底组。
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use std::collections::HashMap;

use file_core::{DirectoryEntry, EntryMetadata, FileKind, SortDirection, SortField};

use super::list_row_layout::ListRowLayout;
use super::*;
use crate::config::{self, UiLanguage};
use crate::model::{BrowserLocation, BrowserPaneId, FileGroupingMode};
use crate::model::{DirectoryEntrySnapshot, EntryEdit};
use crate::root_groups::RootGroupKeys;
use crate::transfer_placeholders::{
    PlaceholderPlacement, TransferPlaceholder, TransferSortOptions,
};
use bennu_theme::list_rows::SelectionRunPosition;

fn file_entry(path: &str, len: u64) -> DirectoryEntry {
    DirectoryEntry::new(
        PathBuf::from(path),
        FileKind::File,
        EntryMetadata {
            len,
            ..EntryMetadata::default()
        },
        false,
        false,
        false,
    )
}

fn directory_entry(path: &str) -> DirectoryEntry {
    DirectoryEntry::new(
        PathBuf::from(path),
        FileKind::Directory,
        EntryMetadata::default(),
        false,
        false,
        false,
    )
}

fn file_placeholder(name: &str) -> TransferPlaceholder {
    TransferPlaceholder {
        name: name.to_owned(),
        target: Path::new("/d").join(name),
        is_directory: false,
        progress: None,
        total_bytes: None,
        enqueued_at: SystemTime::UNIX_EPOCH,
    }
}

fn directory_placeholder(name: &str) -> TransferPlaceholder {
    TransferPlaceholder {
        is_directory: true,
        ..file_placeholder(name)
    }
}

fn grouping(mode: FileGroupingMode, direction: SortDirection) -> root_grouping::RootGrouping {
    root_grouping::RootGrouping {
        mode,
        direction,
        language: UiLanguage::English,
        now: SystemTime::UNIX_EPOCH,
    }
}

/// 根层条目为 /d/a.txt、/d/z.txt 的窗格,和一份行高 40 的空行流(0 号段是根层)。
fn browser_with_a_and_z() -> crate::app::FileBrowser {
    let (mut browser, _) = crate::app::FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/d"));
    browser.tab_mut().entries = vec![file_entry("/d/a.txt", 1), file_entry("/d/z.txt", 1)].into();
    browser
}

fn layout() -> ListRowLayout {
    let mut layout = ListRowLayout::new(0, 40.0, 0.0);
    layout.add_segment(None, 0, 1.0);
    layout
}

fn header(rows: &mut ListRowLayout, title: &str) {
    rows.push_group_header(title.to_owned(), title.to_owned(), 1);
}

#[test]
fn group_header_height_enters_virtual_content_and_reveal_math() {
    let browser = browser_with_a_and_z();
    let pane = browser.pane_view(BrowserPaneId::PRIMARY).unwrap();
    // 行高 40 + 组头 32:内容高、初始窗口、视口范围、reveal 落点全部同口径。
    let mut rows = layout();
    header(&mut rows, "A");
    rows.push_entry(0, 0, 0.0, None);
    header(&mut rows, "B");
    rows.push_entry(0, 1, 0.0, None);

    assert_eq!(rows.content_height(), 144.0);

    let initial = rows.initial_range(2);
    assert_eq!(initial.start, 0);
    assert_eq!(initial.end, 2);
    assert_eq!(initial.before_height, 0.0);
    assert_eq!(initial.after_height, 144.0 - 72.0);

    let viewport = rows.range_for_viewport(30.0, 0.0, 100.0, 0);
    assert_eq!(viewport.start, 0);
    assert_eq!(viewport.end, 2);
    assert_eq!(viewport.before_height, 0.0);
    assert_eq!(viewport.after_height, 72.0);

    // reveal 数学:第二个组头(32)与首条目行(40)都计入 z.txt 之前的偏移。
    assert_eq!(
        rows.vertical_bounds(pane, Path::new("/d/z.txt"), 30.0),
        Some((30.0 + 32.0 + 40.0 + 32.0, 40.0))
    );
}

#[test]
fn selection_run_breaks_at_group_header_rows() {
    let browser = browser_with_a_and_z();
    let pane = browser.pane_view(BrowserPaneId::PRIMARY).unwrap();
    let mut rows = layout();
    rows.push_entry(0, 0, 0.0, None);
    header(&mut rows, "A");
    rows.push_entry(0, 1, 0.0, None);
    let selected: crate::model::SelectedPaths = ["/d/a.txt", "/d/z.txt"]
        .map(PathBuf::from)
        .into_iter()
        .collect();

    // 组头行自身不是条目,不参与连排;两侧条目被它断开成独立单选连排。
    assert_eq!(rows.selection_run_position(pane, 1, &selected), None);
    assert_eq!(
        rows.selection_run_position(pane, 0, &selected),
        Some(SelectionRunPosition::Single)
    );
    assert_eq!(
        rows.selection_run_position(pane, 2, &selected),
        Some(SelectionRunPosition::Single)
    );
}

/// 分组开关来自用户设置：按给定模式建一个浏览器。
fn browser_with_grouping(mode: FileGroupingMode) -> crate::app::FileBrowser {
    let mut config = config::default_user_config();
    config.file_grouping = mode;
    crate::app::FileBrowser::new(config).0
}

#[test]
fn grouping_applies_only_when_enabled() {
    // 展开的子目录平铺由行流构建器保证(见 stripe_index_tests),这里只管开关。
    let browser = browser_with_grouping(FileGroupingMode::NameInitial);
    let folder = BrowserLocation::Directory(PathBuf::from("/workspace"));
    assert!(root_grouping::RootGrouping::for_pane_root(&browser, &folder).is_some());

    // 分组关闭(默认 None):根层也不划分,行流与既有平铺一致。
    let browser = browser_with_grouping(FileGroupingMode::None);
    assert!(root_grouping::RootGrouping::for_pane_root(&browser, &folder).is_none());
}

#[test]
fn rail_entries_derive_from_row_stream_with_render_height_accumulation() {
    // 索引定位与渲染高度累计同口径:组头顶点偏移 = 之前所有行高之和,
    // 末组顶点 + 组头自身高 + 末行 = 内容总高。
    let mut rows = layout();
    header(&mut rows, "A");
    rows.push_entry(0, 0, 0.0, None);
    header(&mut rows, "Z");
    rows.push_entry(0, 1, 0.0, None);

    let rail = rows.rail_entries();
    assert_eq!(rail.len(), 2);
    assert_eq!(rail[0].index_label, "A");
    assert_eq!(rail[0].top_offset, 0.0);
    assert_eq!(rail[1].index_label, "Z");
    assert_eq!(rail[1].top_offset, 32.0 + 40.0);
    assert_eq!(
        rail.last().unwrap().top_offset + 32.0 + 40.0,
        rows.content_height()
    );

    // 门控:两组才显示索引栏。
    assert!(crate::model::file_group_rail_visible(rail));
}

#[test]
fn rail_entries_stay_empty_without_group_header_rows() {
    // 分组关闭(None)/展开子目录平铺时行流没有组头行,索引栏无数据,
    // 渲染层按可见门控直接不挂叠层。
    let mut rows = layout();
    rows.push_entry(0, 0, 0.0, None);
    rows.push_entry(0, 1, 0.0, None);
    assert!(rows.rail_entries().is_empty());
    assert!(!crate::model::file_group_rail_visible(rows.rail_entries()));
}

const BY_NAME: TransferSortOptions = TransferSortOptions {
    field: SortField::Name,
    direction: SortDirection::Ascending,
    directories_first: false,
};

/// 按组分好的样子：（组头, 这组依次是哪些名字）；置顶文件夹那段组头是 None。
fn sections(
    entries: &DirectoryEntrySnapshot,
    placeholders: &[TransferPlaceholder],
    grouping: &root_grouping::RootGrouping,
    keys: &RootGroupKeys,
) -> Vec<(Option<String>, Vec<String>)> {
    let placement = PlaceholderPlacement::new(entries, placeholders, BY_NAME);
    let grouped = keys.partition(&placement, grouping.direction, grouping.language);
    grouped
        .sections
        .iter()
        .map(|section| {
            let mut names = Vec::new();
            let mut placeholders = section.placeholders.iter().peekable();
            for (offset, position) in section.members.clone().enumerate() {
                while let Some((_, placeholder)) =
                    placeholders.next_if(|(before, _)| *before <= offset)
                {
                    names.push(placeholder.name.clone());
                }
                let index = grouped.order[position] as usize;
                names.push(entries[index].name().to_string_lossy().into_owned());
            }
            names.extend(placeholders.map(|(_, placeholder)| placeholder.name.clone()));
            (
                section
                    .descriptor
                    .as_ref()
                    .map(|descriptor| descriptor.title.clone()),
                names,
            )
        })
        .collect()
}

fn computed(
    entries: &DirectoryEntrySnapshot,
    grouping: &root_grouping::RootGrouping,
) -> RootGroupKeys {
    RootGroupKeys::compute(entries, grouping.key_spec(), grouping.now, 0)
}

#[test]
fn directories_and_directory_placeholders_lead_grouped_sections() {
    // 按名字升序且未开 directories_first:目录实体/目录占位与文件交错;分组后两段稳定前置,
    // 文件段保持原相对顺序。
    let entries: DirectoryEntrySnapshot = vec![
        directory_entry("/d/alpha-dir"),
        file_entry("/d/mid.txt", 1),
        file_entry("/d/zeta.txt", 1),
    ]
    .into();
    let placeholders = [
        file_placeholder("zeta-incoming"),
        directory_placeholder("alpha-incoming-dir"),
    ];
    let grouping = grouping(FileGroupingMode::Kind, SortDirection::Ascending);

    let shown = sections(
        &entries,
        &placeholders,
        &grouping,
        &computed(&entries, &grouping),
    );

    assert_eq!(
        shown[0],
        (
            None,
            vec!["alpha-dir".to_owned(), "alpha-incoming-dir".to_owned()]
        )
    );
    assert_eq!(
        shown[1..],
        [
            (
                Some("Documents".to_owned()),
                vec!["mid.txt".to_owned(), "zeta.txt".to_owned()]
            ),
            (Some("Other".to_owned()), vec!["zeta-incoming".to_owned()]),
        ]
    );
}

#[test]
fn groups_follow_rank_keep_their_order_and_reverse_on_descending() {
    let entries: DirectoryEntrySnapshot = ["1file", "apple.txt", "apricot", "avocado.md", "banana"]
        .iter()
        .map(|name| file_entry(&format!("/d/{name}"), 1))
        .collect();
    let names = |list: &[&str]| {
        list.iter()
            .map(|name| (*name).to_owned())
            .collect::<Vec<_>>()
    };

    let ascending = grouping(FileGroupingMode::NameInitial, SortDirection::Ascending);
    assert_eq!(
        sections(&entries, &[], &ascending, &computed(&entries, &ascending))[1..],
        [
            (Some("#".to_owned()), names(&["1file"])),
            (
                Some("A".to_owned()),
                names(&["apple.txt", "apricot", "avocado.md"])
            ),
            (Some("B".to_owned()), names(&["banana"])),
        ]
    );

    // 降序只反转组序列,组内保持原序(沿用现有排序)。
    let descending = grouping(FileGroupingMode::NameInitial, SortDirection::Descending);
    assert_eq!(
        sections(&entries, &[], &descending, &computed(&entries, &descending))[1..],
        [
            (Some("B".to_owned()), names(&["banana"])),
            (
                Some("A".to_owned()),
                names(&["apple.txt", "apricot", "avocado.md"])
            ),
            (Some("#".to_owned()), names(&["1file"])),
        ]
    );

    // 空目录:只剩没有条目的置顶段。
    let empty = DirectoryEntrySnapshot::default();
    assert_eq!(
        sections(&empty, &[], &ascending, &computed(&empty, &ascending)),
        [(None, Vec::new())]
    );
}

#[test]
fn size_grouping_sends_unknown_placeholder_size_to_last_bucket() {
    let entries: DirectoryEntrySnapshot = vec![
        file_entry("/d/a.bin", 100),
        file_entry("/d/b.bin", 300),
        file_entry("/d/c.bin", 700),
    ]
    .into();
    let grouping = grouping(FileGroupingMode::Size, SortDirection::Ascending);

    let shown = sections(
        &entries,
        &[file_placeholder("incoming.bin")],
        &grouping,
        &computed(&entries, &grouping),
    );

    // 已知尺寸 100/300/700 各成一组;未知尺寸占位归最末兜底组。
    let counts = shown[1..]
        .iter()
        .map(|(_, names)| names.len())
        .collect::<Vec<_>>();
    assert_eq!(counts, [1, 1, 2]);
    assert_eq!(shown[3].1[1], "incoming.bin");
}

/// 目录有变化、整表重排时键跟着走，和在新列表上整份重算出来的分组一样（按名字、类型分组：键只看
/// 名字）。
#[test]
fn followed_group_keys_match_a_recompute() {
    let options = file_core::ScanOptions::default();
    let compare = |left: &DirectoryEntry, right: &DirectoryEntry| {
        file_core::compare_entries(left, right, &options)
    };
    let names = [
        "a.png", "B.txt", "c.mp4", "dir", "e.zip", "1.md", "f.png", "zz",
    ];
    let entry_for = |name: &str| {
        if name == "dir" {
            directory_entry(&format!("/d/{name}"))
        } else {
            file_entry(&format!("/d/{name}"), 1)
        }
    };
    for mode in [FileGroupingMode::Kind, FileGroupingMode::NameInitial] {
        let grouping = grouping(mode, SortDirection::Ascending);
        let mut entries = names[..4]
            .iter()
            .map(|name| entry_for(name))
            .collect::<Vec<_>>();
        entries.sort_by(compare);
        let mut entries = DirectoryEntrySnapshot::from(entries);
        let mut keys = computed(&entries, &grouping);
        let changes: HashMap<_, _> = names[4..]
            .iter()
            .map(|name| (PathBuf::from(format!("/d/{name}")), Some(entry_for(name))))
            .chain([(PathBuf::from("/d/B.txt"), None)])
            .collect();
        let edit: EntryEdit = entries.apply_edit(changes, compare).unwrap();
        keys.follow_edit(&entries, &edit);
        assert_eq!(
            sections(&entries, &[], &grouping, &keys),
            sections(&entries, &[], &grouping, &computed(&entries, &grouping))
        );

        let reversed = entries
            .iter()
            .rev()
            .cloned()
            .collect::<DirectoryEntrySnapshot>();
        let new_to_old = (0..entries.len() as u32).rev().collect::<Vec<_>>();
        keys.follow_reorder(reversed.revision(), &new_to_old);
        assert_eq!(
            sections(&reversed, &[], &grouping, &keys),
            sections(&reversed, &[], &grouping, &computed(&reversed, &grouping))
        );
    }
}
