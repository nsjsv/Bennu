//! 每个文件夹自己的排序：选、换了以后哪些列表要重排、写进状态库、拿别的窗口存下的。规则本身在
//! `model/folder_sorts.rs`，谁跟着谁排见 `BrowserTab::sorted_place`。

use std::path::PathBuf;

use bennu_state::{FolderSortStore, StoredFolderSort};

use crate::task::Task;

use super::FileBrowser;
use crate::commands::{read_folder_sorts_command, save_folder_sorts_command};
use crate::context_menu_rows::{sort_row, MenuRow};
use crate::model::{
    BrowserLocation, BrowserPaneId, BrowserViewMode, DirectoryMetadataLoadContext, ListColumnKind,
    ListSortPreference, Message, SortChoice, SortedPlace,
};

impl FileBrowser {
    /// 没单独选过的文件夹用的。
    pub(crate) fn default_sort(&self) -> ListSortPreference {
        ListSortPreference::of(&self.options)
    }

    /// `location` 根层的排序。
    pub(crate) fn root_sort(&self, location: &BrowserLocation) -> ListSortPreference {
        self.folder_sorts.sort_of(
            SortedPlace::of_location(location).as_ref(),
            self.default_sort(),
        )
    }

    /// 右键菜单里 `place` 的「排序方式」。
    pub(crate) fn sort_menu_row(&self, place: &SortedPlace) -> MenuRow {
        sort_row(
            place,
            self.folder_sorts.sort_of(Some(place), self.default_sort()),
            !self.folder_sorts.is_chosen(place),
        )
    }

    /// `context` 那份列表的排序。
    pub(super) fn listing_sort(
        &self,
        context: &DirectoryMetadataLoadContext,
    ) -> ListSortPreference {
        ListSortPreference::of(&self.listing_options(context.pane_id(), context.directory()))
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
            .and_then(|pane| SortedPlace::of_location(&pane.tab().location));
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
        place: SortedPlace,
        choice: SortChoice,
    ) -> Task<Message> {
        let default = self.default_sort();
        if !self.folder_sorts.choose(&place, choice, default) {
            return self.save_folder_sorts();
        }
        self.clear_transient_interaction_state();
        Task::batch([self.save_folder_sorts(), self.relist_sorted_place(&place)])
    }

    /// 设置里换默认排序：没单独选过的都跟着变。
    pub(super) fn select_default_sort(&mut self, sort: ListSortPreference) -> Task<Message> {
        if sort == self.default_sort() {
            return Task::none();
        }
        self.options.sort_field = sort.field;
        self.options.sort_direction = sort.direction;
        self.user_config.list_view_preferences.set_sort(sort);
        Task::batch([
            self.persist_user_preferences_command(),
            self.relist_visible_panes(),
        ])
    }

    /// `place` 的排序变了：看得见的、跟着它排的列表重读（后台标签切过去时本来就重读）。
    fn relist_sorted_place(&mut self, place: &SortedPlace) -> Task<Message> {
        if *place == SortedPlace::Trash {
            // 正在拉的快照按旧顺序排，作废重拉。
            self.invalidate_trash_snapshot_refresh();
        }
        let relisted = self
            .pane_layout
            .visible_pane_ids()
            .into_iter()
            .map(|pane_id| {
                let tab = self.pane_by_id(pane_id).expect("看得见的窗格都在").tab();
                if SortedPlace::of_location(&tab.location).as_ref() == Some(place) {
                    return self.reload_pane(pane_id);
                }
                match (place, tab.view_mode()) {
                    (SortedPlace::Folder(column), BrowserViewMode::Columns) => {
                        self.reload_observed_directory_in_pane(pane_id, column)
                    }
                    (
                        SortedPlace::Folder(_),
                        BrowserViewMode::List | BrowserViewMode::Icons | BrowserViewMode::Gallery,
                    )
                    | (SortedPlace::Trash, _) => Task::none(),
                }
            })
            .collect::<Vec<_>>();
        Task::batch(relisted)
    }

    /// 展开着的各文件夹此刻该按什么排。换视图前后各取一次，见 `relist_reordered_folders`。
    pub(super) fn expanded_folder_sorts(&self) -> Vec<(PathBuf, ListSortPreference)> {
        let pane_id = self.active_pane_id();
        self.tab()
            .expanded_directories
            .keys()
            .map(|path| {
                let options = self.listing_options(pane_id, path);
                (path.clone(), ListSortPreference::of(&options))
            })
            .collect()
    }

    /// 换了视图，展开着的文件夹跟谁排也换了（分栏里各用自己的，列表、图标里跟着根层）：和 `before`
    /// 不一样的重读。
    pub(super) fn relist_reordered_folders(
        &mut self,
        before: Vec<(PathBuf, ListSortPreference)>,
    ) -> Task<Message> {
        let pane_id = self.active_pane_id();
        let relisted = before
            .into_iter()
            .filter(|(path, sort)| {
                ListSortPreference::of(&self.listing_options(pane_id, path)) != *sort
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|(path, _)| self.reload_observed_directory_in_pane(pane_id, &path))
            .collect::<Vec<_>>();
        Task::batch(relisted)
    }

    /// 把改了的交给后台写。状态库还没打开时先攒着，打开以后会再调一次。
    pub(super) fn save_folder_sorts(&mut self) -> Task<Message> {
        let Some(database) = self.state_database.clone() else {
            return Task::none();
        };
        match self.folder_sorts.start_saving() {
            Some(changes) => save_folder_sorts_command(FolderSortStore::from(database), changes),
            None => Task::none(),
        }
    }

    pub(super) fn accept_folder_sorts_saved(
        &mut self,
        outcome: Result<(), String>,
    ) -> Task<Message> {
        self.folder_sorts.finish_saving();
        if let Err(error) = outcome {
            self.show_global_error(tr!("Failed to save the sort order: %1", error));
        }
        self.save_folder_sorts()
    }

    /// 状态库有写入：可能是别的窗口改了哪个文件夹的排序。
    pub(super) fn reread_folder_sorts_command(&self) -> Task<Message> {
        match self.state_database.clone() {
            Some(database) => read_folder_sorts_command(FolderSortStore::from(database)),
            None => Task::none(),
        }
    }

    pub(super) fn accept_stored_folder_sorts(
        &mut self,
        read: Result<Vec<StoredFolderSort>, String>,
    ) -> Task<Message> {
        let stored = match read {
            Ok(stored) => stored,
            Err(error) => {
                // 手上的照用，下次有写入时再读；和重读设置失败一样只记日志。
                tracing::warn!(
                    target: "app_ui::settings",
                    event = "folder_sorts_reread_failed",
                    %error,
                    "could not read the sort orders saved by another Bennu window"
                );
                return Task::none();
            }
        };
        let changed = self.folder_sorts.adopt(stored);
        let relisted = changed
            .iter()
            .map(|place| self.relist_sorted_place(place))
            .collect::<Vec<_>>();
        Task::batch(relisted)
    }
}
