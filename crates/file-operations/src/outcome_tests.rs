use super::*;

fn renamed(from: String, to: String) -> CompletedBatchRename {
    CompletedBatchRename {
        from: Path::new("/files").join(from),
        to: Path::new("/files").join(to),
    }
}

/// 一批批跟着换，和整个一次换到的地方一样：互换的、往后挪一个号的也是。
#[test]
fn following_a_batch_rename_piece_by_piece_ends_where_the_whole_does() {
    const COUNT: usize = ITEMS_PER_EVENT * 3;
    // 挪号的从最后一个改起；互换的两个挨着。
    let shifted = (0..COUNT)
        .rev()
        .map(|index| renamed(format!("{index}"), format!("{}", index + 1)));
    let swapped =
        (0..COUNT).map(|index| renamed(format!("pair {index}"), format!("pair {}", index ^ 1)));
    let renames: Vec<_> = shifted.chain(swapped).collect();
    let outcome = FileOperationOutcome::BatchRename {
        renames: renames.clone(),
    };
    let pieces = FileOperationCompletion::Succeeded(outcome).unannounced_migrations();

    assert!(pieces.len() > 3);
    assert!(pieces
        .iter()
        .all(|piece| piece.len() <= ITEMS_PER_EVENT + 1));
    for rename in renames {
        let followed = pieces.iter().fold(rename.from, |path, piece| {
            path_after_completed_migrations(&path, piece)
        });
        assert_eq!(followed, rename.to);
    }
}
