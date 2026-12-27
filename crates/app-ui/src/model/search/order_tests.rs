use std::path::PathBuf;

use file_core::SortDirection;
use file_search::{SearchOrder, SearchSortDirection, SearchSortField};

use crate::model::search::{SearchWorkspaceSessionId, SearchWorkspaceState, TagsView};
use crate::model::{ListColumnKind, SearchDirectoryScope, SearchEntryTypePreset};

fn search_for(input: &str) -> SearchWorkspaceState {
    let mut search = SearchWorkspaceState::new(
        PathBuf::from("/home/user/docs"),
        PathBuf::from("/home/user"),
        None,
        SearchWorkspaceSessionId(1),
    );
    let _ = search.replace_input(input.to_owned());
    search
}

fn by_name(direction: SearchSortDirection) -> SearchOrder {
    SearchOrder::Field {
        field: SearchSortField::Name,
        direction,
        directories_first: true,
    }
}

#[test]
fn a_new_search_is_ordered_by_relevance() {
    assert_eq!(search_for("report").order(), SearchOrder::Relevance);
}

#[test]
fn clicking_a_column_cycles_ascending_descending_relevance() {
    let mut search = search_for("report");
    assert!(search.click_sort_column(ListColumnKind::Name, true));
    assert_eq!(search.order(), by_name(SearchSortDirection::Ascending));
    assert_eq!(
        search.column_sort_direction(ListColumnKind::Name),
        Some(SortDirection::Ascending)
    );
    assert_eq!(search.column_sort_direction(ListColumnKind::Size), None);

    assert!(search.click_sort_column(ListColumnKind::Name, true));
    assert_eq!(search.order(), by_name(SearchSortDirection::Descending));

    assert!(search.click_sort_column(ListColumnKind::Name, true));
    assert_eq!(search.order(), SearchOrder::Relevance);
    assert_eq!(search.column_sort_direction(ListColumnKind::Name), None);
}

#[test]
fn columns_the_index_cannot_order_are_ignored() {
    let mut search = search_for("report");
    assert!(!search.click_sort_column(ListColumnKind::Owner, true));
    assert!(!search.click_sort_column(ListColumnKind::Permissions, true));
    assert_eq!(search.order(), SearchOrder::Relevance);
}

#[test]
fn the_location_column_orders_by_containing_folder() {
    let mut search = search_for("report");
    assert!(search.click_sort_column(ListColumnKind::Location, false));
    assert_eq!(
        search.order(),
        SearchOrder::Field {
            field: SearchSortField::Location,
            direction: SearchSortDirection::Ascending,
            directories_first: false,
        }
    );
}

#[test]
fn refreshing_the_same_search_keeps_the_chosen_order() {
    let mut search = search_for("report");
    search.click_sort_column(ListColumnKind::Name, true);
    // 末尾空格不改变查询的词。
    let _ = search.replace_input("report ".to_owned());
    search.drop_order_of_previous_search();
    assert_eq!(search.order(), by_name(SearchSortDirection::Ascending));
}

#[test]
fn new_words_filters_or_scope_go_back_to_relevance_for_good() {
    let mut search = search_for("report");
    search.click_sort_column(ListColumnKind::Name, true);
    let _ = search.replace_input("reports".to_owned());
    assert_eq!(search.order(), SearchOrder::Relevance);
    search.drop_order_of_previous_search();
    let _ = search.replace_input("report".to_owned());
    assert_eq!(search.order(), SearchOrder::Relevance);

    search.click_sort_column(ListColumnKind::Name, true);
    search
        .filters
        .toggle_entry_type(SearchEntryTypePreset::Images);
    assert_eq!(search.order(), SearchOrder::Relevance);

    let mut search = search_for("report");
    search.click_sort_column(ListColumnKind::Name, true);
    assert!(search.root.select_scope(SearchDirectoryScope::Home));
    assert_eq!(search.order(), SearchOrder::Relevance);
}

#[test]
fn going_back_to_a_search_restores_its_order() {
    let mut search = search_for("report");
    search.click_sort_column(ListColumnKind::Name, true);
    search.click_sort_column(ListColumnKind::Name, true);
    let restored = SearchWorkspaceState::from_recall(
        search.recall(),
        PathBuf::from("/home/user"),
        SearchWorkspaceSessionId(2),
    );
    assert_eq!(restored.order(), by_name(SearchSortDirection::Descending));
}

/// 标签这一页照文件夹的顺序；点表头换，再点回到文件夹的。打了字要找的，最像的排前面。后退回来还是这样。
#[test]
fn what_has_a_tag_is_ordered_like_a_folder_until_words_are_typed() {
    let mut search = search_for("");
    let folders = file_core::ScanOptions {
        sort_field: file_core::SortField::Name,
        sort_direction: SortDirection::Descending,
        directories_first: true,
        ..Default::default()
    };
    let tag = file_search::TagFilter {
        name: "工作".to_owned(),
        color: None,
    };
    search.show_tags(TagsView::One, tag.into(), &folders);
    let (up, down) = (
        SearchSortDirection::Ascending,
        SearchSortDirection::Descending,
    );
    assert_eq!(search.order(), by_name(down));
    for direction in [up, down, up] {
        assert!(search.click_sort_column(ListColumnKind::Name, true));
        assert_eq!(search.order(), by_name(direction));
    }
    search.click_sort_column(ListColumnKind::Size, true);
    search.click_sort_column(ListColumnKind::Size, true);
    search.click_sort_column(ListColumnKind::Size, true);
    assert_eq!(search.order(), by_name(down), "回到文件夹的");

    let _ = search.replace_input("报告".to_owned());
    assert_eq!(search.order(), SearchOrder::Relevance);
    let _ = search.replace_input(String::new());
    let home = PathBuf::from("/home/user");
    let back =
        SearchWorkspaceState::from_recall(search.recall(), home, SearchWorkspaceSessionId(2));
    assert_eq!(back.tags_view(), Some(TagsView::One));
    assert_eq!(back.order(), by_name(down));
}
