use crate::task::Task;

use super::FileBrowser;
use crate::commands::load_trash_command;
use crate::model::{
    BrowserLocation, BrowserTab, DirectoryCollectionPhase, LoadedTrash, Message, SortedPlace,
    TrashRefreshCompletionDecision, TrashRefreshRequest,
};

impl FileBrowser {
    pub(super) fn accept_trash_refresh_completion(
        &mut self,
        generation: u64,
        outcome: Result<LoadedTrash, String>,
    ) -> Task<Message> {
        match self.trash_refresh.classify_completion(generation) {
            TrashRefreshCompletionDecision::Discard => Task::none(),
            TrashRefreshCompletionDecision::StartReplacement => {
                self.refresh_trash_snapshot_after_change()
            }
            TrashRefreshCompletionDecision::Apply => self.apply_trash_refresh_outcome(outcome),
            TrashRefreshCompletionDecision::ApplyThenRefresh => {
                let applied = self.apply_trash_refresh_outcome(outcome);
                Task::batch([applied, self.refresh_trash_snapshot_after_change()])
            }
        }
    }

    fn apply_trash_refresh_outcome(
        &mut self,
        outcome: Result<LoadedTrash, String>,
    ) -> Task<Message> {
        let loaded = match outcome {
            Ok(loaded) => loaded,
            Err(error) => {
                self.finish_trash_views_loading();
                self.trash_refresh.record_error(error);
                return Task::none();
            }
        };
        self.trash_refresh.clear_error();
        self.show_loaded_trash(&loaded);
        self.trash_refresh.replace_snapshot(loaded.snapshot);

        let trash_pane_ids = self
            .pane_layout
            .visible_pane_ids()
            .into_iter()
            .filter(|pane_id| {
                self.pane_by_id(*pane_id)
                    .is_some_and(|pane| pane.tab().location == BrowserLocation::Trash)
            })
            .collect::<Vec<_>>();
        self.clamp_pane_viewports(&trash_pane_ids);
        let thumbnail_commands = trash_pane_ids
            .into_iter()
            .map(|pane_id| self.schedule_thumbnail_refresh_for_pane(pane_id))
            .collect::<Vec<_>>();
        Task::batch(
            thumbnail_commands
                .into_iter()
                .chain(std::iter::once(self.request_browser_session_save())),
        )
    }

    fn show_loaded_trash(&mut self, loaded: &LoadedTrash) {
        for pane in &mut self.panes {
            for tab in pane
                .tabs
                .iter_mut()
                .filter(|tab| tab.location == BrowserLocation::Trash)
            {
                show_loaded_trash_in(tab, loaded);
            }
            if pane.tab().location == BrowserLocation::Trash {
                pane.directory_loading_placeholder = None;
            }
        }
    }

    fn finish_trash_views_loading(&mut self) {
        for pane in &mut self.panes {
            if pane.tab().location == BrowserLocation::Trash {
                pane.tab_mut().directory_collection_phase = DirectoryCollectionPhase::Ready;
                pane.directory_loading_placeholder = None;
            }
        }
    }

    /// 要显示回收站：有快照正在读就等它。
    pub(super) fn request_trash_snapshot_refresh(&mut self) -> Task<Message> {
        let request = self.trash_refresh.begin_if_idle();
        self.load_trash(request)
    }

    /// 回收站可能变了（磁盘监视报来、文件操作做完、用户要求刷新）：有标签显示回收站就保证再读
    /// 一次在这之后开始的；没有就丢掉快照，免得下次打开先显示过时的。
    pub(super) fn refresh_trash_snapshot_after_change(&mut self) -> Task<Message> {
        if !self.has_trash_tab() {
            self.trash_refresh.discard_snapshot();
            return Task::none();
        }
        let request = self.trash_refresh.begin_after_change();
        self.load_trash(request)
    }

    fn load_trash(&self, request: Option<TrashRefreshRequest>) -> Task<Message> {
        request.map_or_else(Task::none, |request| {
            load_trash_command(
                request,
                self.folder_sorts
                    .scan_options(Some(&SortedPlace::Trash), &self.options),
                self.trash_refresh
                    .snapshot()
                    .map(|snapshot| snapshot.listing.clone()),
            )
        })
    }

    pub(super) fn invalidate_trash_snapshot_refresh(&mut self) {
        self.trash_refresh.invalidate_pending();
    }

    pub(super) fn has_trash_tab(&self) -> bool {
        self.panes
            .iter()
            .flat_map(|pane| pane.tabs.iter())
            .any(|tab| tab.location == BrowserLocation::Trash)
    }
}

fn show_loaded_trash_in(tab: &mut BrowserTab, loaded: &LoadedTrash) {
    tab.entries = loaded.snapshot.listing.clone();
    if let Some(edit) = &loaded.replacement {
        tab.selected_paths.follow_edit(&tab.entries, edit);
    }
    tab.retain_direct_entry_selection();
    tab.close_expanded_directories();
    tab.directory_collection_phase = DirectoryCollectionPhase::Ready;
}
