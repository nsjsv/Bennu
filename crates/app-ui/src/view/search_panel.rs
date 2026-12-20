
use crate::app::FileBrowser;

const SEARCH_INPUT_WIDTH: f32 = 140.0;
const SEARCHING_INPUT_WIDTH: f32 = 320.0;

/// 平时窄，搜索时变宽，长一点的词也看得全。工具栏排版之前要按它算一行放不放得下。
pub(crate) fn search_box_width(browser: &FileBrowser) -> f32 {
    if browser.active_search().is_some() {
        SEARCHING_INPUT_WIDTH
    } else {
        SEARCH_INPUT_WIDTH
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::config;
    use crate::model::search::{SearchWorkspaceSessionId, SearchWorkspaceState};
    use crate::model::BrowserLocation;

    #[test]
    fn the_search_box_widens_while_searching() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/tmp"));
        assert_eq!(search_box_width(&browser), SEARCH_INPUT_WIDTH);
        browser.tab_mut().location = BrowserLocation::Search(Box::new(SearchWorkspaceState::new(
            PathBuf::from("/tmp"),
            PathBuf::from("/home/user"),
            None,
            SearchWorkspaceSessionId(1),
        )));
        assert_eq!(search_box_width(&browser), SEARCHING_INPUT_WIDTH);
    }
}
