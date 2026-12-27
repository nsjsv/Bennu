//! 排编号的先后：按名字、时间、随机，和拿鼠标拖。

use super::*;

#[test]
fn batch_rename_sort_changes_sequence_order() {
    let mut state = state_for_names(&["b.txt", "a.txt"]);
    state.draft.sort.mode = BatchRenameSortMode::NameAscending;
    let sequence = add_rule(&mut state, BatchRenameRuleKind::Sequence);
    {
        let params = sequence_params_mut(&mut state, sequence);
        params.prefix = "Item ".to_owned();
        params.include_original_stem = false;
    }
    state.preview = state.draft.preview();

    assert_eq!(preview_names(&state), vec!["Item 01.txt", "Item 02.txt"]);
    assert_eq!(state.shown(0).original_name, "a.txt");
}

#[test]
fn natural_order_numbers_the_files_as_the_list_shows_them() {
    let mut state = state_for_names(&["file10.txt", "É2", "file2.txt", "file02.txt", "é1"]);
    state.draft.sort.mode = BatchRenameSortMode::NaturalAscending;
    state.preview = state.draft.preview();

    assert_eq!(
        preview_original_names(&state),
        vec!["file02.txt", "file2.txt", "file10.txt", "é1", "É2"]
    );
}

#[test]
fn batch_rename_modified_sort_uses_source_metadata() {
    let mut state =
        state_with_modified(&[("middle.txt", 20), ("oldest.txt", 10), ("newest.txt", 30)]);
    state.draft.sort.mode = BatchRenameSortMode::ModifiedAscending;
    state.preview = state.draft.preview();

    assert_eq!(
        preview_original_names(&state),
        vec!["oldest.txt", "middle.txt", "newest.txt"]
    );

    state.draft.sort.mode = BatchRenameSortMode::ModifiedDescending;
    state.preview = state.draft.preview();

    assert_eq!(
        preview_original_names(&state),
        vec!["newest.txt", "middle.txt", "oldest.txt"]
    );
}

#[test]
fn batch_rename_random_sort_is_deterministic() {
    let mut state = state_with_modified(&[("alpha.txt", 10), ("beta.txt", 20), ("gamma.txt", 30)]);
    state.draft.sort.mode = BatchRenameSortMode::Random;
    state.preview = state.draft.preview();
    let first_order = preview_original_names(&state)
        .into_iter()
        .map(ToOwned::to_owned)
        .collect::<Vec<_>>();

    state.preview = state.draft.preview();

    assert_eq!(preview_original_names(&state), first_order);
    assert_ne!(first_order, vec!["alpha.txt", "beta.txt", "gamma.txt"]);
}

#[test]
fn moving_a_preview_row_keeps_the_order_shown_and_moves_only_that_row() {
    let mut state = state_for_names(&["b.txt", "a.txt", "d.txt", "c.txt"]);
    state.draft.sort.mode = BatchRenameSortMode::NameDescending;
    state.preview = state.draft.preview();
    assert_eq!(
        preview_original_names(&state),
        vec!["d.txt", "c.txt", "b.txt", "a.txt"]
    );

    state.apply_update(BatchRenameMessage::PreviewReordered(3, 1));
    state.preview = state.draft.preview();

    assert_eq!(state.draft.sort.mode, BatchRenameSortMode::SelectionOrder);
    assert_eq!(
        preview_original_names(&state),
        vec!["d.txt", "a.txt", "c.txt", "b.txt"]
    );
}

#[test]
fn a_dragged_rule_lands_where_it_was_dropped() {
    let mut state = state_for_names(&["a.txt", "b.txt"]);
    let insert = add_rule(&mut state, BatchRenameRuleKind::Insert);
    let case = add_rule(&mut state, BatchRenameRuleKind::Case);

    state.apply_update(BatchRenameMessage::RuleReordered(1, 0));

    let order: Vec<u64> = state.draft.rules.iter().map(|rule| rule.id).collect();
    assert_eq!(order, vec![case, insert]);
}
