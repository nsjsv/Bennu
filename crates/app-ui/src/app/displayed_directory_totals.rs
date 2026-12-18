//! 状态栏的当前目录统计（可见文件总大小、隐藏条目数）。要当前目录全部文件的大小：后台把它们的
//! 文件信息补齐，写进条目本身（大小列、按大小排序、选中统计、缩略图都直接用上），再由条目求和。
//! 「当前目录」与地址栏同源：多栏取最深打开的那一栏。

use crate::task::Task;

use super::FileBrowser;
use crate::app::panes::BrowserPaneView;
use crate::commands::ListingScope;
use crate::directory_totals::{
    count_directory_totals, DirectoryFileTotals, DirectoryTotalsKey, DirectoryTotalsState,
};
use crate::model::{
    BrowserPaneId, DirectoryEntrySnapshot, DirectoryMetadataLoadContext, ListingSource, Message,
};

/// 状态栏那个目录显示着的条目和它的扫描结果。
struct DisplayedListing<'a> {
    context: DirectoryMetadataLoadContext,
    entries: &'a DirectoryEntrySnapshot,
    source: &'a ListingSource,
    cancellation: tokio_util::sync::CancellationToken,
    /// 按大小、修改时间排序，还在等全部条目的文件信息才能定顺序。
    order_waits_for_metadata: bool,
}

impl FileBrowser {
    fn displayed_listing<'a>(&'a self, pane: BrowserPaneView<'a>) -> Option<DisplayedListing<'a>> {
        let directory = pane.address_bar_directory()?;
        if pane.current_directory() == Some(directory) {
            return Some(DisplayedListing {
                context: DirectoryMetadataLoadContext::Root {
                    pane_id: pane.id,
                    path: directory.to_path_buf(),
                    collection_generation: self.pane_by_id(pane.id)?.directory_load_generation,
                },
                entries: pane.entries,
                source: pane.listing_source?,
                cancellation: self.directory_load_cancel_for_pane(pane.id),
                order_waits_for_metadata: !self
                    .pane_by_id(pane.id)?
                    .tab()
                    .directory_order_phase
                    .is_ready(),
            });
        }
        let expanded = pane
            .expanded_directories
            .get(directory)
            .filter(|expanded| expanded.status.has_listing())?;
        Some(DisplayedListing {
            context: DirectoryMetadataLoadContext::Expanded {
                pane_id: pane.id,
                path: directory.to_path_buf(),
                load_generation: expanded.load_generation,
            },
            entries: &expanded.entries,
            source: expanded.listing_source.as_ref()?,
            cancellation: expanded.load_cancel.clone().unwrap_or_default(),
            order_waits_for_metadata: !expanded.directory_order_phase.is_ready(),
        })
    }

    /// 把状态栏那个目录要的文件信息补齐（已补上、正在补的不再要）：全部文件的大小（文件夹不计入
    /// 总大小）；按大小、修改时间排序还没定顺序时连文件夹一起要——原来只有列表视图要，图标、分栏
    /// 视图的顺序一直停在等文件信息。每次滚动都会走到这里：都知道了、这一份正在补都直接返回，
    /// 缺哪些条目在后台挑，界面线程不挨个看。
    pub(super) fn schedule_displayed_directory_metadata(
        &mut self,
        pane_id: BrowserPaneId,
    ) -> Task<Message> {
        // 统计还没数出来时先不要：数好了（`accept_directory_totals`）再看缺不缺。
        let totals_known = self
            .current_directory_totals(pane_id)
            .is_none_or(|totals| totals.visible_files_bytes.is_some());
        let Some((context, source, entries, cancellation, every_entry)) =
            self.pane_view(pane_id).and_then(|pane| {
                let listing = self.displayed_listing(pane)?;
                Some((
                    listing.context,
                    listing.source.clone(),
                    listing.entries.clone(),
                    listing.cancellation,
                    listing.order_waits_for_metadata,
                ))
            })
        else {
            return Task::none();
        };
        if totals_known && !every_entry {
            return Task::none();
        }
        let scope = if every_entry {
            ListingScope::Everything
        } else {
            ListingScope::Files
        };
        self.schedule_whole_listing_metadata(context, &source, cancellation, entries, scope)
    }

    /// 状态栏的当前目录统计；目录还没扫完（或不是目录，如回收站、搜索）时没有。还在后台数时是同一目录
    /// 上次的。
    pub(super) fn displayed_directory_totals(
        &self,
        pane_id: BrowserPaneId,
    ) -> Option<DirectoryFileTotals> {
        let pane = self.pane_by_id(pane_id)?;
        let (key, listing) = self.directory_totals_key(pane_id)?;
        let directory = listing.entries.directory()?;
        pane.directory_totals.shown(&key, directory)
    }

    /// 和此刻的条目对得上的统计；还没数出来时没有。
    fn current_directory_totals(&self, pane_id: BrowserPaneId) -> Option<DirectoryFileTotals> {
        let pane = self.pane_by_id(pane_id)?;
        let (key, _) = self.directory_totals_key(pane_id)?;
        pane.directory_totals.current(&key)
    }

    fn directory_totals_key(
        &self,
        pane_id: BrowserPaneId,
    ) -> Option<(DirectoryTotalsKey, DisplayedListing<'_>)> {
        let listing = self.displayed_listing(self.pane_view(pane_id)?)?;
        let key = DirectoryTotalsKey {
            entries_revision: listing.entries.revision(),
            show_hidden: self.user_config.show_hidden_files,
            hidden_entries_seen: listing.source.hidden_entries,
            entry_metadata_revision: self.entry_metadata_revision,
        };
        Some((key, listing))
    }

    /// 可见窗格里统计对不上、又没在数的：交给后台整份数一遍。update 出口调。
    pub(super) fn count_stale_directory_totals(&mut self) -> Task<Message> {
        Task::batch(
            self.stale_directory_totals()
                .into_iter()
                .map(|(pane_id, job)| {
                    // 和读目录后排序、建索引一样在后台执行器上做（一次几毫秒，不碰磁盘）。
                    Task::perform(async move { job.count() }, move |counted| {
                        Message::DirectoryTotalsCounted(pane_id, counted)
                    })
                }),
        )
    }

    fn stale_directory_totals(&self) -> Vec<(BrowserPaneId, TotalsCount)> {
        self.pane_layout
            .visible_pane_ids()
            .into_iter()
            .filter_map(|pane_id| {
                let (key, listing) = self.directory_totals_key(pane_id)?;
                let directory = listing.entries.directory()?.to_path_buf();
                let entries = listing.entries.clone();
                self.pane_by_id(pane_id)?
                    .directory_totals
                    .start_count(key)
                    .then_some((
                        pane_id,
                        TotalsCount {
                            directory,
                            key,
                            entries,
                        },
                    ))
            })
            .collect()
    }

    pub(super) fn accept_directory_totals(
        &mut self,
        pane_id: BrowserPaneId,
        counted: DirectoryTotalsState,
    ) -> Task<Message> {
        let Some(pane) = self.pane_by_id(pane_id) else {
            return Task::none();
        };
        pane.directory_totals.accept(counted);
        // 数出来还有文件的大小不知道：要整份列表的（每次滚动也会走到这里，但只有数好了才知道缺）。
        self.schedule_displayed_directory_metadata(pane_id)
    }

    /// 测试里当场把要数的数完（和后台数的是同一个函数）。
    #[cfg(test)]
    pub(crate) fn count_directory_totals_now(&mut self) {
        for (pane_id, job) in self.stale_directory_totals() {
            drop(self.accept_directory_totals(pane_id, job.count()));
        }
    }
}

/// 交给后台数的一份。
struct TotalsCount {
    directory: std::path::PathBuf,
    key: DirectoryTotalsKey,
    entries: DirectoryEntrySnapshot,
}

impl TotalsCount {
    fn count(self) -> DirectoryTotalsState {
        count_directory_totals(self.directory, self.key, &self.entries)
    }
}

#[cfg(test)]
#[path = "displayed_directory_totals_tests.rs"]
mod tests;
