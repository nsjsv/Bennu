use super::tests::state_among;
use super::*;

fn state_with_manual_name(target_name: &str) -> BatchRenameState {
    let mut state = state_among(&["alpha.txt", "beta.txt"], &[]);
    state.apply_update(BatchRenameMessage::PreviewNameEditStarted(1));
    state.apply_update(BatchRenameMessage::PreviewNameChanged(
        target_name.to_owned(),
    ));
    state.preview = state.draft.preview();
    state
}

#[test]
fn names_the_executor_would_reject_block_apply() {
    for (target_name, reason) in [
        ("", InvalidEntryName::Empty),
        (".", InvalidEntryName::CurrentDirectory),
        ("..", InvalidEntryName::ParentDirectory),
        ("archive/beta.txt", InvalidEntryName::ContainsSlash),
        ("beta\0.txt", InvalidEntryName::ContainsNul),
    ] {
        let state = state_with_manual_name(target_name);

        assert_eq!(
            state.preview.rows[1].status,
            BatchRenamePreviewStatus::InvalidName(reason),
            "{target_name:?}"
        );
        assert!(!state.can_apply(), "{target_name:?}");
    }
}

#[test]
fn a_legal_manual_name_stays_ready() {
    let state = state_with_manual_name("gamma.txt");

    assert_eq!(
        state.preview.rows[1].status,
        BatchRenamePreviewStatus::Ready
    );
    assert!(state.can_apply());
}
