use std::path::PathBuf;

use file_operations::{
    FileOperationCompletion, FileOperationHistoryEligibility, FileOperationOutcome,
};

use super::*;
use crate::model::BrowserLocation;

fn looking_at(folder: &str) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from(folder));
    browser
}

fn ends(browser: &mut FileBrowser, outcome: FileOperationOutcome) {
    drop(browser.accept_finished_task(1, FileOperationCompletion::Succeeded(outcome)));
}

fn moved(source: &str, target: &str) -> FileOperationOutcome {
    FileOperationOutcome::Move {
        transfers: vec![CompletedTransfer {
            source: source.into(),
            target: target.into(),
        }],
        left_behind: Vec::new(),
        history_eligibility: FileOperationHistoryEligibility::Replayable,
        metadata_loss: Default::default(),
    }
}

fn sentence(browser: &FileBrowser) -> Option<String> {
    browser
        .undo_offer()
        .map(|(sentence, _)| sentence.to_owned())
}

/// 说的永远是下一次撤销要撤的那一件：又做了别的、已经撤了，就不说了，按不到另一件事上。
#[test]
fn the_offer_always_speaks_of_what_undo_would_take_back() {
    let mut browser = looking_at("/work");
    ends(&mut browser, moved("/work/a.txt", "/docs/a.txt"));
    let first = browser.undo_offer().expect("说去了哪").1;

    ends(&mut browser, moved("/work/b.txt", "/docs/b.txt"));
    assert!(sentence(&browser).expect("换成后一件").contains("b.txt"));
    browser.withdraw_undo_offer(first);
    assert!(sentence(&browser).is_some(), "前一句到点了不收后一句");

    let rename = FileOperationOutcome::Rename {
        from: "/work/c.txt".into(),
        to: "/work/d.txt".into(),
    };
    ends(&mut browser, rename);
    assert_eq!(sentence(&browser), None);

    ends(&mut browser, moved("/work/e.txt", "/docs/e.txt"));
    assert!(sentence(&browser).is_some());
    drop(browser.undo_file_operation());
    assert_eq!(sentence(&browser), None);
}

/// 后一件没做成，前一件的那句马上收掉：还挂着会以为说的是刚才这件。
#[test]
fn a_later_failure_takes_down_the_offer_of_the_one_before() {
    let mut browser = looking_at("/work");
    ends(&mut browser, moved("/work/a.txt", "/docs/a.txt"));
    let refused = FileOperationCompletion::Failed {
        error: "没有权限".to_owned(),
        partial_outcome: FileOperationOutcome::NoHistory,
    };
    drop(browser.accept_finished_task(2, refused));
    assert_eq!(sentence(&browser), None);
}

/// 挪到开着的文件夹里的，看得见它落在那，不用说。
#[test]
fn a_move_that_lands_in_sight_is_not_announced() {
    let mut browser = looking_at("/work");
    ends(&mut browser, moved("/docs/a.txt", "/work/a.txt"));
    assert_eq!(sentence(&browser), None);
}
