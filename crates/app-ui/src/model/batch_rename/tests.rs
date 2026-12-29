#[cfg(unix)]
use std::ffi::OsString;
#[cfg(unix)]
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use file_core::{DirectoryEntry, EntryMetadata, FileKind};

use super::*;
use crate::model::{DirectoryEntrySnapshot, OperationTargets};

fn file(path: PathBuf, modified_secs: Option<u64>) -> DirectoryEntry {
    let metadata = EntryMetadata {
        modified: modified_secs.map(|secs| UNIX_EPOCH + Duration::from_secs(secs)),
        ..EntryMetadata::default()
    };
    DirectoryEntry::new(path, FileKind::File, metadata, false)
}

fn directory(path: PathBuf) -> DirectoryEntry {
    DirectoryEntry::new(path, FileKind::Directory, EntryMetadata::default(), false)
}

/// `folder` 里的 `chosen` 一起改名，`others` 也在里面、没选。
fn sources(
    folder: &Path,
    chosen: Vec<DirectoryEntry>,
    others: Vec<DirectoryEntry>,
) -> Result<BatchRenameSources, BatchRenameSourceNameError> {
    let count = chosen.len();
    let listing: DirectoryEntrySnapshot = chosen.into_iter().chain(others).collect();
    let mut targets = OperationTargets::default();
    targets.push(&listing, 0..count);
    BatchRenameSources::read(folder.to_path_buf(), &targets, &listing)
}

pub(super) fn state_among(names: &[&str], others: &[&str]) -> BatchRenameState {
    let folder = Path::new("/tmp");
    let files = |names: &[&str]| {
        names
            .iter()
            .map(|name| file(folder.join(name), None))
            .collect()
    };
    BatchRenameState::new(sources(folder, files(names), files(others)).unwrap())
}

fn state_for_names(names: &[&str]) -> BatchRenameState {
    state_among(names, &[])
}

fn state_with_modified(files: &[(&str, u64)]) -> BatchRenameState {
    let folder = Path::new("/tmp");
    let files = files
        .iter()
        .map(|(name, modified)| file(folder.join(name), Some(*modified)))
        .collect();
    BatchRenameState::new(sources(folder, files, Vec::new()).unwrap())
}

fn add_rule(state: &mut BatchRenameState, kind: BatchRenameRuleKind) -> u64 {
    state.apply_update(BatchRenameMessage::AddRuleSelected(kind));
    state.draft.rules.last().expect("rule appended").id
}

fn rule_params_mut(state: &mut BatchRenameState, id: u64) -> &mut BatchRenameRuleParams {
    &mut state
        .draft
        .rules
        .iter_mut()
        .find(|rule| rule.id == id)
        .expect("rule exists")
        .params
}

fn replace_params_mut(state: &mut BatchRenameState, id: u64) -> &mut BatchRenameReplaceRule {
    match rule_params_mut(state, id) {
        BatchRenameRuleParams::Replace(params) => params,
        _ => panic!("expected replace rule"),
    }
}

fn insert_params_mut(state: &mut BatchRenameState, id: u64) -> &mut BatchRenameInsertRule {
    match rule_params_mut(state, id) {
        BatchRenameRuleParams::Insert(params) => params,
        _ => panic!("expected insert rule"),
    }
}

fn slice_params_mut(state: &mut BatchRenameState, id: u64) -> &mut BatchRenameSliceRule {
    match rule_params_mut(state, id) {
        BatchRenameRuleParams::Slice(params) => params,
        _ => panic!("expected slice rule"),
    }
}

fn remove_params_mut(state: &mut BatchRenameState, id: u64) -> &mut BatchRenameRemoveRule {
    match rule_params_mut(state, id) {
        BatchRenameRuleParams::Remove(params) => params,
        _ => panic!("expected remove rule"),
    }
}

fn sequence_params_mut(state: &mut BatchRenameState, id: u64) -> &mut BatchRenameSequenceRule {
    match rule_params_mut(state, id) {
        BatchRenameRuleParams::Sequence(params) => params,
        _ => panic!("expected sequence rule"),
    }
}

fn random_params_mut(state: &mut BatchRenameState, id: u64) -> &mut BatchRenameRandomRule {
    match rule_params_mut(state, id) {
        BatchRenameRuleParams::Random(params) => params,
        _ => panic!("expected random rule"),
    }
}

fn extension_params_mut(state: &mut BatchRenameState, id: u64) -> &mut BatchRenameExtensionRule {
    match rule_params_mut(state, id) {
        BatchRenameRuleParams::Extension(params) => params,
        _ => panic!("expected extension rule"),
    }
}

fn list_params_mut(state: &mut BatchRenameState, id: u64) -> &mut BatchRenameListRule {
    match rule_params_mut(state, id) {
        BatchRenameRuleParams::List(params) => params,
        _ => panic!("expected list rule"),
    }
}

fn regex_params_mut(state: &mut BatchRenameState, id: u64) -> &mut BatchRenameRegexRule {
    match rule_params_mut(state, id) {
        BatchRenameRuleParams::Regex(params) => params,
        _ => panic!("expected regex rule"),
    }
}

fn template_params_mut(state: &mut BatchRenameState, id: u64) -> &mut BatchRenameTemplateRule {
    match rule_params_mut(state, id) {
        BatchRenameRuleParams::Template(params) => params,
        _ => panic!("expected template rule"),
    }
}

fn preview_names(state: &BatchRenameState) -> Vec<&str> {
    state
        .preview
        .rows
        .iter()
        .map(|row| row.target_name.as_str())
        .collect()
}

fn preview_names_now(state: &mut BatchRenameState) -> Vec<&str> {
    state.preview = state.draft.preview();
    preview_names(state)
}

fn preview_original_names(state: &BatchRenameState) -> Vec<&str> {
    (0..state.draft.count())
        .map(|row| state.shown(row).original_name)
        .collect()
}

#[cfg(unix)]
#[test]
fn a_name_that_is_not_utf8_is_refused_by_its_path() {
    let folder = Path::new("/tmp");
    let odd = folder.join(OsString::from_vec(b"entry-\x80".to_vec()));
    let chosen = vec![file(folder.join("a.txt"), None), file(odd.clone(), None)];

    let error = sources(folder, chosen, Vec::new()).unwrap_err();

    assert_eq!(error.path, odd);
}

#[cfg(unix)]
#[test]
fn batch_rename_plan_preserves_non_utf8_parent_path() {
    let parent = PathBuf::from("/tmp").join(OsString::from_vec(b"parent-\x80".to_vec()));
    let chosen = ["first.txt", "second.txt"].map(|name| file(parent.join(name), None));
    let mut state = BatchRenameState::new(sources(&parent, chosen.to_vec(), Vec::new()).unwrap());
    let sequence = add_rule(&mut state, BatchRenameRuleKind::Sequence);
    sequence_params_mut(&mut state, sequence).prefix = "renamed ".to_owned();
    state.preview = state.draft.preview();

    assert!(state.can_apply());
    let plan = state.into_plan();
    assert_eq!(plan[0].from, parent.join("first.txt"));
    assert!(plan
        .iter()
        .all(|item| item.to.parent() == Some(parent.as_path())));
}

#[test]
fn empty_pipeline_leaves_all_names_unchanged() {
    let mut state = state_for_names(&["a.txt", "b.txt"]);
    state.preview = state.draft.preview();

    assert_eq!(preview_names(&state), vec!["a.txt", "b.txt"]);
    assert!(state
        .preview
        .rows
        .iter()
        .all(|row| row.status == BatchRenamePreviewStatus::Unchanged));
    assert!(!state.can_apply());
}

#[test]
fn batch_rename_sequence_prefixes_number_and_preserves_extension() {
    let mut state = state_for_names(&["report.txt", "notes.txt"]);
    let sequence = add_rule(&mut state, BatchRenameRuleKind::Sequence);
    {
        let params = sequence_params_mut(&mut state, sequence);
        params.prefix = "File ".to_owned();
        params.start_input = "3".to_owned();
        params.padding_input = "3".to_owned();
    }
    state.preview = state.draft.preview();

    assert_eq!(
        preview_names(&state),
        vec!["File 003 report.txt", "File 004 notes.txt"]
    );
}

/// 文件夹没有扩展名：名字里的点后面也是名字，规则照样改得到；改扩展名的规则不动文件夹。
#[test]
fn a_dot_in_a_folder_name_does_not_start_an_extension() {
    let parent = Path::new("/tmp");
    let chosen = vec![
        directory(parent.join("v1.2 draft")),
        file(parent.join("v1.2 draft.txt"), None),
    ];
    let mut state = BatchRenameState::new(sources(parent, chosen, Vec::new()).unwrap());
    let replace = add_rule(&mut state, BatchRenameRuleKind::Replace);
    let params = replace_params_mut(&mut state, replace);
    params.find = "draft".to_owned();
    params.replacement = "final".to_owned();
    let extension = add_rule(&mut state, BatchRenameRuleKind::Extension);
    let params = extension_params_mut(&mut state, extension);
    params.mode = BatchRenameExtensionMode::Replace;
    params.replacement = "md".to_owned();
    assert_eq!(
        preview_names_now(&mut state),
        ["v1.2 final", "v1.2 final.md"]
    );
    state.apply_update(BatchRenameMessage::RuleRemoved(replace));
    state.apply_update(BatchRenameMessage::RuleRemoved(extension));
    let sequence = add_rule(&mut state, BatchRenameRuleKind::Sequence);
    let params = sequence_params_mut(&mut state, sequence);
    params.prefix = "Trip ".to_owned();
    params.include_original_stem = false;
    assert_eq!(preview_names_now(&mut state), ["Trip 01", "Trip 02.txt"]);
}

/// 位数随便填多大，都只是一个长得用不了的名字。
#[test]
fn any_number_of_digits_can_be_asked_for() {
    let mut state = state_for_names(&["a.txt", "b.txt"]);
    let sequence = add_rule(&mut state, BatchRenameRuleKind::Sequence);
    for digits in ["70000", "99999999999999999999", "18446744073709551615"] {
        sequence_params_mut(&mut state, sequence).padding_input = digits.to_owned();
        assert_eq!(preview_names_now(&mut state).len(), 2);
        crate::batch_rename_labels::rule_summary(&state.draft.rules[0]);
    }
}

/// 刚加上、还没填的规则不改也不报错；「编号」一加上就编。只写一个空格的正则也照样算。
#[test]
fn a_rule_just_added_is_never_an_error() {
    for kind in BatchRenameRuleKind::ALL {
        let mut state = state_for_names(&["my report.txt"]);
        let id = add_rule(&mut state, kind);
        let expected = match kind {
            BatchRenameRuleKind::Sequence => "01 my report.txt",
            _ => "my report.txt",
        };
        assert_eq!(preview_names_now(&mut state), [expected], "{kind:?}");
        assert_ne!(
            state.preview.rows[0].status,
            BatchRenamePreviewStatus::RuleError
        );
        if kind == BatchRenameRuleKind::Regex {
            let params = regex_params_mut(&mut state, id);
            params.pattern = " ".to_owned();
            params.replacement = "_".to_owned();
            assert_eq!(preview_names_now(&mut state), ["my_report.txt"]);
        }
    }
}

/// 没有扩展名的不留一个光秃秃的点；名字里本来就写着的 `{n2}` 是名字，不当成变量。
#[test]
fn a_template_fills_in_names_as_they_are() {
    let mut state = state_for_names(&["README", "{n2}.txt", "ends."]);
    let template = add_rule(&mut state, BatchRenameRuleKind::Template);
    template_params_mut(&mut state, template).template = "{stem}-{n2}.{ext}".to_owned();
    assert_eq!(
        preview_names_now(&mut state),
        ["README-01", "{n2}-02.txt", "ends-03"]
    );
}

#[test]
fn batch_rename_sequence_respects_step() {
    let mut state = state_for_names(&["report.txt", "notes.txt"]);
    let sequence = add_rule(&mut state, BatchRenameRuleKind::Sequence);
    {
        let params = sequence_params_mut(&mut state, sequence);
        params.prefix = "File ".to_owned();
        params.start_input = "3".to_owned();
        params.step_input = "5".to_owned();
        params.padding_input = "3".to_owned();
    }
    state.preview = state.draft.preview();

    assert_eq!(
        preview_names(&state),
        vec!["File 003 report.txt", "File 008 notes.txt"]
    );
}

#[test]
fn batch_rename_replace_insert_slice_and_case_follow_pipeline_order() {
    let mut state = state_for_names(&["summer draft.txt", "winter draft.txt"]);
    let replace = add_rule(&mut state, BatchRenameRuleKind::Replace);
    {
        let params = replace_params_mut(&mut state, replace);
        params.find = "draft".to_owned();
        params.replacement = "photo".to_owned();
    }
    let insert = add_rule(&mut state, BatchRenameRuleKind::Insert);
    {
        let params = insert_params_mut(&mut state, insert);
        params.text = "2026 ".to_owned();
        params.position_input = "0".to_owned();
    }
    let slice = add_rule(&mut state, BatchRenameRuleKind::Slice);
    {
        let params = slice_params_mut(&mut state, slice);
        params.start_input = "0".to_owned();
        params.length_input = "11".to_owned();
    }
    let case = add_rule(&mut state, BatchRenameRuleKind::Case);
    assert!(matches!(
        rule_params_mut(&mut state, case),
        BatchRenameRuleParams::Case(BatchRenameCaseRule::Unchanged)
    ));
    if let BatchRenameRuleParams::Case(case) = rule_params_mut(&mut state, case) {
        *case = BatchRenameCaseRule::Uppercase;
    }
    state.preview = state.draft.preview();

    assert_eq!(
        preview_names(&state),
        vec!["2026 SUMMER.txt", "2026 WINTER.txt"]
    );
}

#[test]
fn batch_rename_disabled_rule_is_skipped_by_pipeline() {
    let mut state = state_for_names(&["draft-a.txt", "draft-b.txt"]);
    let replace = add_rule(&mut state, BatchRenameRuleKind::Replace);
    {
        let params = replace_params_mut(&mut state, replace);
        params.find = "draft".to_owned();
        params.replacement = "final".to_owned();
    }
    state.preview = state.draft.preview();
    assert_eq!(preview_names(&state), vec!["final-a.txt", "final-b.txt"]);

    state.apply_update(BatchRenameMessage::RuleEnabledToggled(replace));
    state.preview = state.draft.preview();
    assert_eq!(preview_names(&state), vec!["draft-a.txt", "draft-b.txt"]);

    state.apply_update(BatchRenameMessage::RuleEnabledToggled(replace));
    state.preview = state.draft.preview();
    assert_eq!(preview_names(&state), vec!["final-a.txt", "final-b.txt"]);
}

#[test]
fn batch_rename_rule_removal_and_selection_followups() {
    let mut state = state_for_names(&["a.txt", "b.txt"]);
    let first = add_rule(&mut state, BatchRenameRuleKind::Replace);
    let second = add_rule(&mut state, BatchRenameRuleKind::Sequence);

    assert_eq!(state.selected_rule, Some(second));
    state.apply_update(BatchRenameMessage::RuleRemoved(second));
    assert_eq!(state.selected_rule, Some(first));
    assert_eq!(state.draft.rules.len(), 1);

    state.apply_update(BatchRenameMessage::RuleRemoved(first));
    assert_eq!(state.selected_rule, None);
    assert!(state.draft.rules.is_empty());
}

#[test]
fn batch_rename_replace_supports_first_last_range_and_ignore_case() {
    let mut state = state_for_names(&["foo-foo-FOO.txt", "demo.txt"]);
    let replace = add_rule(&mut state, BatchRenameRuleKind::Replace);
    {
        let params = replace_params_mut(&mut state, replace);
        params.find = "foo".to_owned();
        params.replacement = "bar".to_owned();
        params.scope = BatchRenameReplaceScope::First;
    }
    state.preview = state.draft.preview();
    assert_eq!(preview_names(&state)[0], "bar-foo-FOO.txt");

    {
        let params = replace_params_mut(&mut state, replace);
        params.scope = BatchRenameReplaceScope::Last;
        params.ignore_case = true;
    }
    state.preview = state.draft.preview();
    assert_eq!(preview_names(&state)[0], "foo-foo-bar.txt");

    {
        let params = replace_params_mut(&mut state, replace);
        params.scope = BatchRenameReplaceScope::Range;
        params.ignore_case = false;
        params.range_start_input = "4".to_owned();
        params.range_length_input = "7".to_owned();
    }
    state.preview = state.draft.preview();
    assert_eq!(preview_names(&state)[0], "foo-bar-FOO.txt");
}

#[test]
fn batch_rename_per_rule_params_are_isolated() {
    let mut state = state_for_names(&["photo.jpg", "notes.txt"]);
    let first = add_rule(&mut state, BatchRenameRuleKind::Replace);
    let second = add_rule(&mut state, BatchRenameRuleKind::Replace);
    replace_params_mut(&mut state, first).find = "first-find".to_owned();
    replace_params_mut(&mut state, second).find = "second-find".to_owned();

    assert_eq!(replace_params_mut(&mut state, first).find, "first-find");
    assert_eq!(replace_params_mut(&mut state, second).find, "second-find");
}

#[test]
fn batch_rename_insert_supports_after_anchor() {
    let mut state = state_for_names(&["photo_final.txt", "notes.txt"]);
    let insert = add_rule(&mut state, BatchRenameRuleKind::Insert);
    {
        let params = insert_params_mut(&mut state, insert);
        params.mode = BatchRenameInsertMode::AfterAnchor;
        params.anchor = "photo".to_owned();
        params.text = "-2026".to_owned();
    }
    state.preview = state.draft.preview();

    assert_eq!(
        preview_names(&state),
        vec!["photo-2026_final.txt", "notes.txt-2026"]
    );
}

#[test]
fn batch_rename_insert_scope_controls_extension_inclusion() {
    let mut state = state_for_names(&["photo.jpg", "notes.txt"]);
    let insert = add_rule(&mut state, BatchRenameRuleKind::Insert);
    {
        let params = insert_params_mut(&mut state, insert);
        params.mode = BatchRenameInsertMode::Position;
        params.position_input = "7".to_owned();
        params.text = "-x".to_owned();
    }
    state.preview = state.draft.preview();
    assert_eq!(preview_names(&state)[0], "photo.j-xpg");

    insert_params_mut(&mut state, insert).ignore_extension = true;
    state.preview = state.draft.preview();
    assert_eq!(preview_names(&state)[0], "photo-x.jpg");
}

#[test]
fn batch_rename_insert_scope_applies_to_after_and_anchor_modes() {
    let mut state = state_for_names(&["photo.jpg", "notes.txt"]);
    let insert = add_rule(&mut state, BatchRenameRuleKind::Insert);
    {
        let params = insert_params_mut(&mut state, insert);
        params.mode = BatchRenameInsertMode::After;
        params.text = "-x".to_owned();
    }
    state.preview = state.draft.preview();
    assert_eq!(preview_names(&state)[0], "photo.jpg-x");

    insert_params_mut(&mut state, insert).ignore_extension = true;
    state.preview = state.draft.preview();
    assert_eq!(preview_names(&state)[0], "photo-x.jpg");

    {
        let params = insert_params_mut(&mut state, insert);
        params.mode = BatchRenameInsertMode::AfterAnchor;
        params.anchor = "jpg".to_owned();
        params.ignore_extension = false;
    }
    state.preview = state.draft.preview();
    assert_eq!(preview_names(&state)[0], "photo.jpg-x");

    insert_params_mut(&mut state, insert).ignore_extension = true;
    state.preview = state.draft.preview();
    assert_eq!(preview_names(&state)[0], "photo-x.jpg");
}

#[test]
fn batch_rename_extension_rule_runs_after_full_name_insert() {
    let mut state = state_for_names(&["photo.jpg", "notes.txt"]);
    let insert = add_rule(&mut state, BatchRenameRuleKind::Insert);
    {
        let params = insert_params_mut(&mut state, insert);
        params.mode = BatchRenameInsertMode::Position;
        params.position_input = "7".to_owned();
        params.text = "-x".to_owned();
    }
    let extension = add_rule(&mut state, BatchRenameRuleKind::Extension);
    extension_params_mut(&mut state, extension).mode = BatchRenameExtensionMode::Uppercase;
    state.preview = state.draft.preview();

    assert_eq!(preview_names(&state)[0], "photo.J-XPG");
}

#[test]
fn batch_rename_slice_supports_after_anchor() {
    let mut state = state_for_names(&["photo_final.txt", "notes.txt"]);
    let slice = add_rule(&mut state, BatchRenameRuleKind::Slice);
    {
        let params = slice_params_mut(&mut state, slice);
        params.mode = BatchRenameSliceMode::AfterAnchor;
        params.anchor = "photo_".to_owned();
        params.length_input = "5".to_owned();
    }
    state.preview = state.draft.preview();

    assert_eq!(preview_names(&state), vec!["final.txt", ".txt"]);
}

#[test]
fn batch_rename_case_invert_flips_stem_letter_case() {
    let mut state = state_for_names(&["AbC.txt", "xYz.txt"]);
    let case = add_rule(&mut state, BatchRenameRuleKind::Case);
    if let BatchRenameRuleParams::Case(value) = rule_params_mut(&mut state, case) {
        *value = BatchRenameCaseRule::InvertCase;
    }
    state.preview = state.draft.preview();

    assert_eq!(preview_names(&state), vec!["aBc.txt", "XyZ.txt"]);
}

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

#[test]
fn batch_rename_preview_name_edit_overrides_single_target() {
    let mut state = state_for_names(&["alpha.txt", "beta.txt"]);
    let replace = add_rule(&mut state, BatchRenameRuleKind::Replace);

    state.apply_update(BatchRenameMessage::PreviewNameEditStarted(1));
    assert_eq!(state.shown(0).editing, None);
    assert_eq!(state.shown(1).editing, Some("beta.txt"));

    state.apply_update(BatchRenameMessage::PreviewNameChanged(
        "chosen.md".to_owned(),
    ));
    state.preview = state.draft.preview();
    assert_eq!(preview_names(&state), vec!["alpha.txt", "chosen.md"]);

    {
        let params = replace_params_mut(&mut state, replace);
        params.find = "alpha".to_owned();
        params.replacement = "renamed".to_owned();
    }
    state.preview = state.draft.preview();
    assert_eq!(preview_names(&state), vec!["renamed.txt", "chosen.md"]);

    state.apply_update(BatchRenameMessage::PreviewNameEditCommitted);
    assert_eq!(state.shown(1).editing, None);
    let plan = state.into_plan();
    assert_eq!(plan[1].from, PathBuf::from("/tmp/beta.txt"));
    assert_eq!(plan[1].to, PathBuf::from("/tmp/chosen.md"));
}

#[test]
fn batch_rename_extension_modes_transform_extension() {
    let mut state = state_for_names(&["photo.JPEG", "archive.tar"]);
    let extension = add_rule(&mut state, BatchRenameRuleKind::Extension);
    {
        let params = extension_params_mut(&mut state, extension);
        params.mode = BatchRenameExtensionMode::Replace;
        params.replacement = ".bak".to_owned();
    }
    state.preview = state.draft.preview();
    assert_eq!(preview_names(&state), vec!["photo.bak", "archive.bak"]);

    extension_params_mut(&mut state, extension).mode = BatchRenameExtensionMode::Remove;
    state.preview = state.draft.preview();
    assert_eq!(preview_names(&state), vec!["photo", "archive"]);
}

#[test]
fn batch_rename_random_is_deterministic() {
    let mut state = state_for_names(&["photo.jpg", "photo.jpg"]);
    let random = add_rule(&mut state, BatchRenameRuleKind::Random);
    {
        let params = random_params_mut(&mut state, random);
        params.mode = BatchRenameRandomMode::Suffix;
        params.length_input = "4".to_owned();
        params.alphabet = "ab".to_owned();
    }
    state.preview = state.draft.preview();
    let first_preview = preview_names(&state)
        .into_iter()
        .map(ToOwned::to_owned)
        .collect::<Vec<_>>();

    state.preview = state.draft.preview();
    assert_eq!(preview_names(&state), first_preview);
    assert!(first_preview.iter().all(|name| name.ends_with(".jpg")));
}

#[test]
fn batch_rename_remove_text_and_range() {
    let mut state = state_for_names(&["draft-2026-final.txt", "draft-2027-final.txt"]);
    let remove = add_rule(&mut state, BatchRenameRuleKind::Remove);
    {
        let params = remove_params_mut(&mut state, remove);
        params.text = "draft-".to_owned();
        params.start_input = "4".to_owned();
        params.length_input = "1".to_owned();
    }
    state.preview = state.draft.preview();

    assert_eq!(
        preview_names(&state),
        vec!["2026final.txt", "2027final.txt"]
    );
}

#[test]
fn batch_rename_remove_character_classes() {
    let mut state = state_for_names(&["Ab 中-12(测).txt", "xY 9!.txt"]);
    let remove = add_rule(&mut state, BatchRenameRuleKind::Remove);
    {
        let params = remove_params_mut(&mut state, remove);
        params.mode = BatchRenameRemoveMode::CharacterClasses;
        params.classes = vec![
            BatchRenameRemoveClass::Uppercase,
            BatchRenameRemoveClass::Digits,
            BatchRenameRemoveClass::Symbols,
            BatchRenameRemoveClass::Brackets,
            BatchRenameRemoveClass::Whitespace,
            BatchRenameRemoveClass::Hanzi,
        ];
    }
    state.preview = state.draft.preview();

    assert_eq!(preview_names(&state), vec!["b.txt", "x.txt"]);
}

#[test]
fn batch_rename_list_overrides_target_names_by_order() {
    let mut state = state_for_names(&["b.txt", "a.txt"]);
    state.draft.sort.mode = BatchRenameSortMode::NameAscending;
    let list = add_rule(&mut state, BatchRenameRuleKind::List);
    list_params_mut(&mut state, list).names = "first.md|second.md".to_owned();
    state.preview = state.draft.preview();

    assert_eq!(preview_names(&state), vec!["first.md", "second.md"]);
}

#[test]
fn batch_rename_template_numbering_is_independent_with_padding() {
    let mut state = state_for_names(&["report.txt", "notes.md"]);
    let template = add_rule(&mut state, BatchRenameRuleKind::Template);
    template_params_mut(&mut state, template).template = "{n3}-{original_stem}.{ext}".to_owned();
    state.preview = state.draft.preview();

    assert_eq!(
        preview_names(&state),
        vec!["001-report.txt", "002-notes.md"]
    );
}

#[test]
fn batch_rename_template_applies_to_pipeline_output() {
    let mut state = state_for_names(&["draft-a.txt", "draft-b.txt"]);
    let replace = add_rule(&mut state, BatchRenameRuleKind::Replace);
    {
        let params = replace_params_mut(&mut state, replace);
        params.find = "draft".to_owned();
        params.replacement = "final".to_owned();
    }
    let template = add_rule(&mut state, BatchRenameRuleKind::Template);
    template_params_mut(&mut state, template).template = "[{stem}]".to_owned();
    state.preview = state.draft.preview();

    // 模板的 {stem} 引用上一条规则的输出（final-a），而非原始名
    assert_eq!(preview_names(&state), vec!["[final-a]", "[final-b]"]);
}

#[test]
fn batch_rename_template_accepts_localized_labels() {
    let mut state = state_for_names(&["a.txt", "b.txt"]);
    let template = add_rule(&mut state, BatchRenameRuleKind::Template);
    template_params_mut(&mut state, template).template = format!(
        "{}{}{}",
        BatchRenameTemplateToken::OriginalNameWithoutExtension.localized_labels()[1],
        BatchRenameTemplateToken::Number001.localized_labels()[1],
        BatchRenameTemplateToken::OriginalExtension.localized_labels()[1],
    );
    state.preview = state.draft.preview();

    assert_eq!(preview_names(&state), vec!["a001.txt", "b002.txt"]);
    assert!(state.can_apply());
}

#[test]
fn batch_rename_regex_replaces_whole_target_name() {
    let mut state = state_for_names(&["IMG_0001.JPG", "IMG_0002.JPG"]);
    let regex = add_rule(&mut state, BatchRenameRuleKind::Regex);
    {
        let params = regex_params_mut(&mut state, regex);
        params.pattern = r"IMG_(\d+)".to_owned();
        params.replacement = "photo-$1".to_owned();
    }
    state.preview = state.draft.preview();

    assert_eq!(
        preview_names(&state),
        vec!["photo-0001.JPG", "photo-0002.JPG"]
    );
}

#[test]
fn batch_rename_invalid_regex_blocks_apply() {
    let mut state = state_for_names(&["a.txt", "b.txt"]);
    let regex = add_rule(&mut state, BatchRenameRuleKind::Regex);
    regex_params_mut(&mut state, regex).pattern = "(".to_owned();
    state.preview = state.draft.preview();

    assert!(state
        .preview
        .rows
        .iter()
        .all(|row| row.status == BatchRenamePreviewStatus::RuleError));
    assert!(!state.can_apply());
    assert!(state.rule_trouble(regex).unwrap().contains('1'));
}

#[test]
fn batch_rename_preview_marks_duplicate_targets() {
    let mut state = state_for_names(&["a.txt", "b.txt"]);
    let slice = add_rule(&mut state, BatchRenameRuleKind::Slice);
    slice_params_mut(&mut state, slice).start_input = "99".to_owned();
    state.preview = state.draft.preview();

    assert!(state
        .preview
        .rows
        .iter()
        .all(|row| row.status == BatchRenamePreviewStatus::DuplicateTarget));
    assert!(!state.can_apply());
}

#[test]
fn batch_rename_preview_marks_existing_unselected_target() {
    let mut state = state_among(&["report.txt", "notes.txt"], &["taken.txt"]);
    let replace = add_rule(&mut state, BatchRenameRuleKind::Replace);
    {
        let params = replace_params_mut(&mut state, replace);
        params.find = "report".to_owned();
        params.replacement = "taken".to_owned();
    }
    state.preview = state.draft.preview();

    assert_eq!(
        state.preview.rows[0].status,
        BatchRenamePreviewStatus::ExistingTarget
    );
    assert!(!state.can_apply());
}

#[test]
fn token_selection_appends_label_and_closes_menu() {
    let mut state = state_for_names(&["a.txt", "b.txt"]);
    let template = add_rule(&mut state, BatchRenameRuleKind::Template);
    template_params_mut(&mut state, template).token_menu_open = true;

    state.apply_update(BatchRenameMessage::TemplateTokenSelected(
        template,
        BatchRenameTemplateToken::Number01,
    ));

    assert_eq!(
        template_params_mut(&mut state, template).template,
        format!(
            "{}{}",
            BatchRenameTemplateToken::OriginalName.label(),
            BatchRenameTemplateToken::Number01.label(),
        )
    );
    assert!(!template_params_mut(&mut state, template).token_menu_open);
}

