//! 搜索：输入停下才搜、旧的不算，清空 / 后退回到原文件夹，结果里能确认。

use super::*;
use bennu_theme::list_rows::LIST_SNIPPET_LINE_HEIGHT;

use crate::picker_session::expansion::{LIST_HEADER_HEIGHT, LIST_ROW_HEIGHT};
use crate::picker_session::picker_location::SearchSpec;
use crate::picker_session::search::SearchMatch;

fn searching(session: &mut PickerSession, text: &str) -> SessionEffect {
    let SessionEffect::StabilizeSearchInput { generation } =
        session.update(SessionMessage::SearchInputChanged(text.to_owned()))
    else {
        panic!("typing waits for the input to settle");
    };
    session.update(SessionMessage::SearchInputStabilized { generation })
}

fn results(location: PickerLocation, paths: &[PathBuf]) -> SessionMessage {
    let entries = paths
        .iter()
        .enumerate()
        .map(|(rank, path)| {
            DirectoryEntry::new(
                path.clone(),
                FileKind::File,
                file_core::entry::EntryMetadata::default(),
                false,
            )
            .with_discovery_index(rank)
        })
        .collect();
    SessionMessage::ScanReady(Box::new(DirectoryScanResult {
        location,
        outcome: Ok(DirectoryScanOutcome {
            entries,
            ..DirectoryScanOutcome::default()
        }),
    }))
}

#[test]
fn typing_searches_below_the_folder_once_the_input_settles() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    let root = session.current_directory().unwrap().to_path_buf();

    // 还在打字：旧的停笔回信不算。
    let SessionEffect::StabilizeSearchInput { generation: stale } =
        session.update(SessionMessage::SearchInputChanged("rep".to_owned()))
    else {
        panic!("typing waits");
    };
    session.update(SessionMessage::SearchInputChanged("report".to_owned()));
    let effect = session.update(SessionMessage::SearchInputStabilized { generation: stale });
    assert!(matches!(effect, SessionEffect::None));

    let effect = searching(&mut session, "report");
    let expected = PickerLocation::Search(SearchSpec::Typed {
        root: root.clone(),
        terms: "report".to_owned(),
    });
    assert!(matches!(&effect, SessionEffect::NavigateLocation(location) if *location == expected));
    assert_eq!(*session.location(), expected);
    assert_eq!(session.search_input(), "report");

    // 改关键词：换掉这一条历史，后退一步就回到原文件夹。
    searching(&mut session, "report 2026");
    session.update(SessionMessage::NavigateBack);
    assert_eq!(*session.location(), PickerLocation::Directory(root.clone()));
    assert_eq!(session.search_input(), "");
    // 再前进：搜索框里回到那次的关键词。
    session.update(SessionMessage::NavigateForward);
    assert_eq!(session.search_input(), "report 2026");

    // 清空：回到原文件夹。
    let effect = session.update(SessionMessage::SearchCleared);
    assert!(matches!(
        &effect,
        SessionEffect::NavigateLocation(location) if *location == PickerLocation::Directory(root.clone())
    ));
}

#[test]
fn a_search_result_confirms_with_its_real_path_and_sorts_back_to_relevance() {
    let (mut session, mut receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    let root = session.current_directory().unwrap().to_path_buf();
    searching(&mut session, "b");
    let found = [root.join("deep/b.txt"), root.join("a-b.txt")];
    session.update(results(session.location().clone(), &found));
    // 按相关度：来时的先后。
    assert_eq!(session.row_path(0), found[0]);
    assert_eq!(session.list_columns()[1], ListColumn::Location);

    // 点「名称」排：a-b 在前；再点两次回到相关度。
    session.update(SessionMessage::SortColumnClicked {
        column: ListColumn::Name,
    });
    assert_eq!(session.row_path(0), found[1]);
    session.update(SessionMessage::SortColumnClicked {
        column: ListColumn::Name,
    });
    session.update(SessionMessage::SortColumnClicked {
        column: ListColumn::Name,
    });
    assert_eq!(session.active_sort(), None);
    assert_eq!(session.row_path(0), found[0]);

    session.update(session.entry_double_click(0));
    let Ok(PickerResolution::Confirmed(payload)) = receiver.try_recv() else {
        panic!("the result is returned");
    };
    assert_eq!(payload.paths, vec![found[0].clone()]);
}

#[test]
#[allow(clippy::single_range_in_vec_init)]
fn a_content_match_shows_its_snippet_under_the_name_in_a_taller_row() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    let root = session.current_directory().unwrap().to_path_buf();
    searching(&mut session, "invoice");
    let searched = session.location().clone();
    let notes = root.join("notes.txt");
    let invoice = root.join("invoice.pdf");
    let SessionMessage::ScanReady(mut result) =
        results(searched, &[notes.clone(), invoice.clone()])
    else {
        unreachable!();
    };
    let Ok(scan) = &mut result.outcome else {
        unreachable!();
    };
    let in_content = SearchMatch {
        snippet: Some("pay the invoice by Friday".to_owned()),
        snippet_highlights: vec![8..15],
        ..SearchMatch::default()
    };
    let in_name = SearchMatch {
        name_highlights: vec![0..7],
        ..SearchMatch::default()
    };
    scan.search_matches
        .insert(notes.clone(), in_content.clone());
    scan.search_matches.insert(invoice.clone(), in_name);
    session.update(SessionMessage::ScanReady(result));
    assert_eq!(session.view_mode(), PickerViewMode::List);
    assert_eq!(session.search_match(&notes), Some(&in_content));

    // 有摘要的那行多一行摘要，后面的行跟着往下挪：键盘揭示、框选、只排看得见的行都按它算。
    let snippet_row = LIST_ROW_HEIGHT + LIST_SNIPPET_LINE_HEIGHT;
    assert_eq!(session.row_path(0), notes);
    assert_eq!(session.list_row_height(0), snippet_row);
    assert_eq!(session.list_row_height(1), LIST_ROW_HEIGHT);
    assert_eq!(
        session.cursor_row_span(1),
        (LIST_HEADER_HEIGHT + snippet_row, LIST_ROW_HEIGHT)
    );
    assert_eq!(
        session.list_rows_between(snippet_row, snippet_row + 1.0),
        1..2
    );

    // 离开搜索：没有要标的字，行高回到一样。
    session.update(SessionMessage::NavigateBack);
    assert_eq!(session.search_match(&notes), None);
    session.update(results(PickerLocation::Directory(root), &[notes]));
    assert_eq!(session.list_row_height(0), LIST_ROW_HEIGHT);
}

/// 侧栏标签树：有下层的收着，箭头展开、收起；下层的一行点开是它这一支、哪种颜色都算。
#[test]
fn sidebar_tags_fold_and_a_row_opens_its_whole_branch() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    let tag = |name: &str, color| file_core::Tag {
        name: file_core::TagName::parse(name).unwrap(),
        color,
    };
    session.accept_sidebar_part(crate::picker_session::SidebarPart::Tags(vec![
        tag("工作", file_core::TagColor::Red),
        tag("工作/发票", file_core::TagColor::Blue),
    ]));
    let rows = |session: &PickerSession| {
        bennu_sidebar::tag_tree_rows(
            &session.sidebar().tags,
            None,
            &session.sidebar().unfolded_tags,
        )
    };

    assert_eq!(rows(&session).len(), 1);
    let key = rows(&session)[0].key.clone();
    session.update(SessionMessage::SidebarTagFoldToggled { key: key.clone() });
    let unfolded = rows(&session);
    assert_eq!(unfolded.len(), 2);
    assert_eq!(
        crate::picker_session::sidebar_searches::tag_row_filter(&unfolded[1]),
        file_search::TagFilter {
            name: "工作/发票".to_owned(),
            color: None,
        }
    );
    session.update(SessionMessage::SidebarTagFoldToggled { key });
    assert_eq!(rows(&session).len(), 1);
}

/// 侧栏点开的标签（这一支，哪种颜色都算）、智能文件夹：整个索引里找，地址栏没有文件夹，搜索框是空的；
/// 在里面打字从家目录新搜一次（后退还回得去），Esc 回到点它之前在的地方。
#[test]
fn a_sidebar_tag_searches_everywhere_and_esc_goes_back_to_where_it_was_opened() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    let folder = session.current_directory().unwrap().to_path_buf();
    let filter = file_search::TagFilter {
        name: "工作".to_owned(),
        color: None,
    };
    let tagged = PickerLocation::Search(SearchSpec::Tag(filter.clone()));

    let effect = session.update(SessionMessage::SidebarTagPressed { filter });
    assert!(matches!(&effect, SessionEffect::NavigateLocation(location) if *location == tagged));
    assert_eq!(session.search_input(), "");
    assert_eq!(session.breadcrumb_directory(), None);

    searching(&mut session, "invoice");
    assert_eq!(
        *session.location(),
        PickerLocation::Search(SearchSpec::Typed {
            root: session.home_dir().to_path_buf(),
            terms: "invoice".to_owned(),
        })
    );
    session.update(SessionMessage::NavigateBack);
    assert_eq!(*session.location(), tagged);

    session.update(SessionMessage::SearchCleared);
    assert_eq!(*session.location(), PickerLocation::Directory(folder));

    let smart = "会议 类型:文档".to_owned();
    session.update(SessionMessage::SidebarSmartFolderPressed {
        query: smart.clone(),
    });
    assert_eq!(
        *session.location(),
        PickerLocation::Search(SearchSpec::SmartFolder(smart))
    );
}
