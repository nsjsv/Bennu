//! 侧栏里拖着换了先后：收藏、智能文件夹自己就是有先后的一串，直接改；别的记在 [`bennu_sidebar::SidebarOrder`]。

use std::path::PathBuf;

use bennu_sidebar::SidebarSection;

use super::FileBrowser;
use crate::model::Message;
use crate::task::Task;

/// 松手时侧栏新的先后。
#[derive(Debug, Clone)]
pub(crate) enum SidebarArrangement {
    /// 画着的几组。
    Sections(Vec<SidebarSection>),
    Favorites(Vec<PathBuf>),
    SmartFolders(Vec<String>),
    /// 别的组里并排的几项，按认得出那一项的键。
    Entries(SidebarSection, Vec<String>),
}

impl FileBrowser {
    pub(super) fn arrange_sidebar(&mut self, arrangement: SidebarArrangement) -> Task<Message> {
        match arrangement {
            SidebarArrangement::Sections(shown) => {
                self.user_config.sidebar_order.arrange_sections(&shown);
            }
            SidebarArrangement::Favorites(paths) => return self.arrange_favorites(&paths),
            SidebarArrangement::SmartFolders(queries) => self.user_config.smart_folders = queries,
            SidebarArrangement::Entries(section, keys) => {
                self.user_config
                    .sidebar_order
                    .arrange_entries(section, keys);
                if section == SidebarSection::Tags {
                    self.relist_tags();
                }
            }
        }
        self.persist_user_preferences_command()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragged_favorites_and_groups_stay_where_they_were_dropped() {
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        for name in ["/a", "/b", "/c"] {
            drop(browser.add_sidebar_bookmark(PathBuf::from(name)));
        }
        let favorites = |browser: &FileBrowser| -> Vec<PathBuf> {
            let locations = browser.sidebar_favorite_locations();
            locations
                .into_iter()
                .map(|location| location.path)
                .collect()
        };
        let mut wanted = favorites(&browser);
        wanted.rotate_right(1);
        drop(browser.arrange_sidebar(SidebarArrangement::Favorites(wanted.clone())));
        assert_eq!(favorites(&browser), wanted);

        use SidebarSection::{Devices, Favorites, Network, Places};
        let shown = vec![Devices, Places, Favorites, Network];
        drop(browser.arrange_sidebar(SidebarArrangement::Sections(shown)));
        // 存进设置、再读回来还是那样。
        let mut reread = crate::config::default_user_config();
        browser
            .user_config
            .user_preferences()
            .apply_to_user_config(&mut reread);
        assert_eq!(reread.sidebar_order.sections()[0], Devices);
        assert_eq!(
            reread.sidebar_favorites,
            browser.user_config.sidebar_favorites
        );
    }

    /// 哪一组都能收起，存着；往收着的一组里加东西就展开它，别的还收着。
    #[test]
    fn a_folded_group_opens_again_when_something_is_added_to_it() {
        use SidebarSection::{Devices, Favorites, SmartFolders};
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        let all = [Favorites, SmartFolders, Devices];
        for section in all {
            drop(browser.update(Message::SidebarSectionFoldToggled(section)));
        }
        let folded = |browser: &FileBrowser| {
            let mut reread = crate::config::default_user_config();
            let saved = browser.user_config.user_preferences();
            saved.apply_to_user_config(&mut reread);
            all.map(|section| reread.sidebar_folded.contains(section))
        };
        assert_eq!(folded(&browser), [true, true, true]);
        drop(browser.add_sidebar_bookmark(PathBuf::from("/a")));
        assert_eq!(folded(&browser), [false, true, true]);
        drop(browser.save_smart_folder("报告".to_owned()));
        assert_eq!(folded(&browser), [false, false, true]);
    }
}
