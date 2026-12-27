use std::path::PathBuf;

use super::*;
use crate::model::{BrowserLocation, BrowserTab, BrowserViewMode};

#[test]
fn column_tab_drop_destination_follows_displayed_directory_only_for_columns() {
    let root = PathBuf::from("/workspace");
    let deepest = root.join("project/src");
    let mut tab = BrowserTab::directory(1, root.clone());
    tab.deepest_open_column_directory = Some(deepest.clone());

    tab.choose_view_mode(BrowserViewMode::Columns);
    assert_eq!(
        tab.file_drop_destination(),
        Some(TabDropDestination::Directory(deepest)),
    );

    for mode in [BrowserViewMode::List, BrowserViewMode::Icons] {
        tab.choose_view_mode(mode);
        assert_eq!(
            tab.file_drop_destination(),
            Some(TabDropDestination::Directory(root.clone())),
        );
    }

    assert_eq!(
        BrowserTab::at(2, BrowserLocation::Trash).file_drop_destination(),
        Some(TabDropDestination::Trash),
    );
}
