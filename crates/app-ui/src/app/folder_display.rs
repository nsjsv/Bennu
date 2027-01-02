//! 每个文件夹自己的显示方式：选、换了以后哪些列表和标签要跟上、写进状态库、拿别的窗口存下的。规则本身在
//! `model/folder_displays.rs`，哪份列表听谁的见 `BrowserTab::display_place`。
//!
//! 排序、分组现取，看着同一个文件夹的窗格都一样。视图是标签自己的，进一个位置时照记的换上（`arrive_at`）：分屏两侧
//! 看同一个文件夹，可以一边列表一边大图。

use std::collections::HashMap;
use std::path::PathBuf;

use bennu_state::{FolderDisplayStore, StoredFolderDisplay};

use crate::task::Task;

use super::FileBrowser;
use crate::commands::{read_folder_displays_command, save_folder_displays_command};
use crate::context_menu_rows::view_rows::{display_row, grouping_row, sort_row, view_row};
use crate::context_menu_rows::MenuRow;
use crate::model::{
    BrowserLocation, BrowserPaneId, BrowserTab, BrowserViewMode, DirectoryMetadataLoadContext,
    FileGroupingMode, FolderDisplay, FolderDisplayMessage, ListColumnKind, ListSortPreference,
    Message, RememberedPlace, SortChoice,
};

/// 看得见的各份列表此刻按什么排。改显示方式前后各取一次，见 `relist_resorted`。
#[derive(PartialEq)]
pub(super) struct ShownSorts {
    trash: ListSortPreference,
    roots: HashMap<BrowserPaneId, ListSortPreference>,
    /// 就地展开着的、分栏里开着的。
    expanded: HashMap<(BrowserPaneId, PathBuf), ListSortPreference>,
}

impl FileBrowser {
    /// 没单独改过的文件夹用的。
    pub(crate) fn default_display(&self) -> FolderDisplay {
        FolderDisplay {
            view_mode: self.user_config.browser_view_mode,
            sort: self.default_sort(),
            grouping: self.user_config.file_grouping,
        }
    }

    /// 测试里没单独改过的文件夹都这样看。
    #[cfg(test)]
    pub(crate) fn show_folders_in(&mut self, view_mode: BrowserViewMode) {
        self.user_config.browser_view_mode = view_mode;
    }

    fn default_sort(&self) -> ListSortPreference {
        ListSortPreference::of(&self.options)
    }

    /// `location` 根层的排序。
    pub(crate) fn root_sort(&self, location: &BrowserLocation) -> ListSortPreference {
        let default = self.default_sort();
        RememberedPlace::of_location(location).map_or(default, |place| {
            self.folder_displays.sort_of(&place, default)
        })
    }

    /// `location` 根层按什么分组。搜索结果按搜索给的顺序排，分组会把它打散，不分。
    pub(crate) fn root_grouping(&self, location: &BrowserLocation) -> FileGroupingMode {
        RememberedPlace::of_location(location).map_or(FileGroupingMode::None, |place| {
            self.display_of(&place).grouping
        })
    }

    pub(super) fn display_of(&self, place: &RememberedPlace) -> FolderDisplay {
        self.folder_displays
            .display_of(place, self.default_display())
    }

    /// `context` 那份列表的排序。
    pub(super) fn listing_sort(
        &self,
        context: &DirectoryMetadataLoadContext,
    ) -> ListSortPreference {
        ListSortPreference::of(&self.listing_options(context.pane_id(), context.directory()))
    }

    /// 进 `location` 时用哪种视图：记着的；没得记的（搜索结果、局域网）还是现在这种。
    pub(super) fn view_mode_on_arrival(&self, location: &BrowserLocation) -> BrowserViewMode {
        RememberedPlace::of_location(location).map_or_else(
            || self.tab().chosen_view_mode(),
            |place| self.display_of(&place).view_mode,
        )
    }

    /// 活动标签离开原来的地方，换到 `location`，视图跟着换成那里的。
    pub(super) fn arrive_at(&mut self, location: BrowserLocation) {
        let view_mode = self.view_mode_on_arrival(&location);
        let tab = self.tab_mut();
        tab.leave();
        tab.location = location;
        tab.choose_view_mode(view_mode);
    }

    /// 新建一个看着 `location` 的标签。
    pub(super) fn new_tab_at(&self, id: usize, location: BrowserLocation) -> BrowserTab {
        let view_mode = self.view_mode_on_arrival(&location);
        let mut tab = BrowserTab::at(id, location);
        tab.choose_view_mode(view_mode);
        tab
    }

    /// `place` 此刻看到的样子：视图是活动标签的（分栏里右边那几栏也是分栏看的），排序、分组是它自己的。
    fn shown_display(&self, place: &RememberedPlace) -> FolderDisplay {
        FolderDisplay {
            view_mode: self.tab().chosen_view_mode(),
            ..self.display_of(place)
        }
    }

    /// 空白处菜单末尾，`place` 怎么看：视图、排序、分组、显示方式。分栏不分组。
    pub(crate) fn display_menu_rows(&self, place: &RememberedPlace) -> Vec<MenuRow> {
        let default = self.default_display();
        let display = self.display_of(place);
        let follows_default_sort = !self.folder_displays.has_own_sort(place);
        let grouping = (self.tab().view_mode() != BrowserViewMode::Columns)
            .then(|| grouping_row(place, display.grouping));
        let shown = self.shown_display(place);
        let subfolders_too = place.folder().map(|folder| {
            let alike = self
                .folder_displays
                .subfolders_look_like(folder, shown, default);
            (folder.to_path_buf(), alike)
        });
        let everywhere = shown == default;
        let follows_default = self.folder_displays.follows_default(place);
        let tab = self.tab();
        // 这里看不了的（回收站里的分栏）不列。
        let views = BrowserViewMode::ALL
            .into_iter()
            .filter(|view_mode| tab.view_mode_when_chosen(*view_mode) == *view_mode);
        let view = view_row(views, tab.view_mode());
        [view, sort_row(place, display.sort, follows_default_sort)]
            .into_iter()
            .chain(grouping)
            .chain([display_row(
                place,
                subfolders_too,
                everywhere,
                follows_default,
            )])
            .collect()
    }

    pub(super) fn update_folder_display(&mut self, message: FolderDisplayMessage) -> Task<Message> {
        match message {
            FolderDisplayMessage::ViewChosen(view_mode) => {
                self.select_browser_view_mode(self.active_pane_id(), view_mode)
            }
            FolderDisplayMessage::SortChosen(place, choice) => {
                self.choose_folder_sort(place, choice)
            }
            FolderDisplayMessage::GroupingChosen(place, grouping) => {
                let display = self.display_of(&place);
                self.change_displays(|browser| {
                    browser.remember_display(
                        &place,
                        FolderDisplay {
                            grouping,
                            ..display
                        },
                    );
                })
            }
            FolderDisplayMessage::GivenToSubfolders(folder) => {
                let place = RememberedPlace::Folder(folder.clone());
                let shown = self.shown_display(&place);
                let default = self.default_display();
                self.change_displays(|browser| {
                    browser.remember_display(&place, shown);
                    browser
                        .folder_displays
                        .remember_for_subfolders(&folder, shown, default);
                })
            }
            FolderDisplayMessage::MadeDefault(place) => {
                let shown = self.shown_display(&place);
                let changed = self.choose_default_display(shown);
                self.remember_display(&place, shown);
                Task::batch([changed, self.save_folder_displays()])
            }
            FolderDisplayMessage::DefaultChosen(display) => self.choose_default_display(display),
            FolderDisplayMessage::Forgotten(place) => {
                self.change_displays(|browser| browser.folder_displays.forget(&place))
            }
            FolderDisplayMessage::Saved(outcome) => self.accept_folder_displays_saved(outcome),
            FolderDisplayMessage::StoredRead(read) => self.accept_stored_folder_displays(read),
        }
    }

    /// 点表头排序。搜索结果的顺序属于那次搜索，只改它、对全部结果重搜；文件夹改它自己的。
    pub(super) fn select_list_sort_column(
        &mut self,
        pane_id: BrowserPaneId,
        column: ListColumnKind,
    ) -> Task<Message> {
        if let Some(session_id) = self.pane_search_session(pane_id) {
            return self.sort_search_by_column(session_id, column);
        }
        let place = self
            .pane_by_id(pane_id)
            .and_then(|pane| RememberedPlace::of_location(&pane.tab().location));
        match (place, column.sort_field()) {
            (Some(place), Some(field)) => {
                self.choose_folder_sort(place, SortChoice::HeaderClick(field))
            }
            // 局域网里没有可排的；所有者这些列只能看，不能排。
            (None, _) | (_, None) => Task::none(),
        }
    }

    pub(super) fn choose_folder_sort(
        &mut self,
        place: RememberedPlace,
        choice: SortChoice,
    ) -> Task<Message> {
        let default = self.default_display();
        self.change_displays(|browser| {
            browser.folder_displays.choose_sort(&place, choice, default);
        })
    }

    /// 换默认的：没单独改过的都跟着变。
    fn choose_default_display(&mut self, default: FolderDisplay) -> Task<Message> {
        let changed = self.change_displays(|browser| {
            browser.user_config.browser_view_mode = default.view_mode;
            browser.user_config.file_grouping = default.grouping;
            browser
                .user_config
                .list_view_preferences
                .set_sort(default.sort);
            browser.follow_default_sort();
        });
        Task::batch([changed, self.persist_user_preferences_command()])
    }

    /// 列目录的规则里那份默认排序，照设置里的。
    pub(super) fn follow_default_sort(&mut self) {
        let sort = self.user_config.list_view_preferences.sort();
        self.options.sort_field = sort.field;
        self.options.sort_direction = sort.direction;
    }

    pub(super) fn remember_display(&mut self, place: &RememberedPlace, display: FolderDisplay) {
        let default = self.default_display();
        self.folder_displays.remember(place, display, default);
    }

    /// 改显示方式都经过这里（工具栏上换视图除外，那只换正看着的标签）：改之前、改之后各看一遍，排序不一样了的
    /// 列表重读，记着的视图变了的标签换过去。
    fn change_displays(&mut self, change: impl FnOnce(&mut Self)) -> Task<Message> {
        let sorts = self.shown_sorts();
        let views = self.remembered_views();
        change(self);
        let turned = self
            .remembered_views()
            .into_iter()
            .filter(|view| !views.contains(view))
            .collect::<Vec<_>>();
        let mut tasks = vec![self.save_folder_displays()];
        for (pane_id, tab_id, view_mode) in turned {
            tasks.push(self.show_tab_as(pane_id, tab_id, view_mode));
        }
        if self.shown_sorts() != sorts {
            self.clear_transient_interaction_state();
        }
        tasks.push(self.relist_resorted(&sorts));
        self.clamp_visible_pane_viewports();
        Task::batch(tasks)
    }

    /// 各标签那里记着的视图。
    fn remembered_views(&self) -> Vec<(BrowserPaneId, usize, BrowserViewMode)> {
        let tabs = self
            .panes
            .iter()
            .flat_map(|pane| pane.tabs.iter().map(move |tab| (pane.id, tab)));
        tabs.filter_map(|(pane_id, tab)| {
            let place = RememberedPlace::of_location(&tab.location)?;
            Some((pane_id, tab.id, self.display_of(&place).view_mode))
        })
        .collect()
    }

    pub(super) fn shown_sorts(&self) -> ShownSorts {
        let mut sorts = ShownSorts {
            trash: self.root_sort(&BrowserLocation::Trash),
            roots: HashMap::new(),
            expanded: HashMap::new(),
        };
        for pane_id in self.pane_layout.visible_pane_ids() {
            let tab = self.pane_tab(pane_id);
            if RememberedPlace::of_location(&tab.location).is_none() {
                continue;
            }
            sorts.roots.insert(pane_id, self.root_sort(&tab.location));
            for folder in tab.expanded_directories.keys() {
                let options = self.listing_options(pane_id, folder);
                let listing = (pane_id, folder.clone());
                sorts
                    .expanded
                    .insert(listing, ListSortPreference::of(&options));
            }
        }
        sorts
    }

    /// 和 `before` 比，排序变了的列表重读；之后才展开的本来就是照新的读的。后台标签切过去时会重读。
    pub(super) fn relist_resorted(&mut self, before: &ShownSorts) -> Task<Message> {
        let mut now = self.shown_sorts();
        if now.trash != before.trash {
            // 正在拉的快照按旧顺序排，作废重拉。
            self.invalidate_trash_snapshot_refresh();
        }
        let resorted = |old: Option<&ListSortPreference>, sort: &ListSortPreference| {
            old.is_some_and(|old| old != sort)
        };
        now.roots
            .retain(|pane_id, sort| resorted(before.roots.get(pane_id), sort));
        // 根层重读时，展开着的一起重读。
        now.expanded.retain(|listing, sort| {
            !now.roots.contains_key(&listing.0) && resorted(before.expanded.get(listing), sort)
        });
        let mut tasks = Vec::new();
        for pane_id in now.roots.into_keys() {
            tasks.push(self.reload_pane(pane_id));
        }
        for (pane_id, folder) in now.expanded.into_keys() {
            tasks.push(self.reload_observed_directory_in_pane(pane_id, &folder));
        }
        Task::batch(tasks)
    }

    /// 把改了的交给后台写。状态库还没打开时先攒着，打开以后会再调一次。
    pub(super) fn save_folder_displays(&mut self) -> Task<Message> {
        let Some(database) = self.state_database.clone() else {
            return Task::none();
        };
        match self.folder_displays.start_saving() {
            Some(changes) => {
                save_folder_displays_command(FolderDisplayStore::from(database), changes)
            }
            None => Task::none(),
        }
    }

    fn accept_folder_displays_saved(&mut self, outcome: Result<(), String>) -> Task<Message> {
        self.folder_displays.finish_saving();
        if let Err(error) = outcome {
            self.show_global_error(tr!("Failed to save how folders are shown: %1", error));
        }
        self.save_folder_displays()
    }

    /// 状态库有写入：可能是别的窗口改了哪个文件夹的显示方式。
    pub(super) fn reread_folder_displays_command(&self) -> Task<Message> {
        match self.state_database.clone() {
            Some(database) => read_folder_displays_command(FolderDisplayStore::from(database)),
            None => Task::none(),
        }
    }

    /// 别的窗口改了：排序、分组这里也跟着变，开着的标签不换视图。
    pub(super) fn accept_stored_folder_displays(
        &mut self,
        read: Result<Vec<StoredFolderDisplay>, String>,
    ) -> Task<Message> {
        let stored = match read {
            Ok(stored) => stored,
            Err(error) => {
                // 手上的照用，下次有写入时再读；和重读设置失败一样只记日志。
                tracing::warn!(
                    target: "app_ui::settings",
                    event = "folder_displays_reread_failed",
                    %error,
                    "could not read how folders are shown as saved by another Bennu window"
                );
                return Task::none();
            }
        };
        let sorts = self.shown_sorts();
        self.folder_displays.adopt(stored);
        self.clamp_visible_pane_viewports();
        self.relist_resorted(&sorts)
    }
}

#[cfg(test)]
#[path = "folder_display_tests.rs"]
mod tests;
