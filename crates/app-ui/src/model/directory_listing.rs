//! 一个目录读完之后界面留着的东西：按显示顺序的条目快照（只有这一份），和补文件信息用的来源。
//!
//! 扫描结果（扫描顺序的条目加排好的下标）只在后台读目录时存在，落地前就换成快照。原来界面同时留着
//! 扫描顺序那份和显示顺序那份，每次变化都从前一份重建后一份；补信息那边还握着加载时的数组，变化之后
//! 新条目它看不到、删过条目后下标对不上。

use std::path::PathBuf;

use file_core::{
    DirectoryDiscovery, DirectoryEntry, DirectoryMetadataResolver, SortDirection, SortField,
};

use super::{DirectoryEntrySnapshot, DirectoryMetadataLoadContext, EntryEdit};

/// 补信息的来源。条目本身在快照里，补信息的请求直接带条目，这里不握条目。
#[derive(Debug, Clone)]
pub(crate) struct ListingSource {
    resolver: DirectoryMetadataResolver,
    /// 读到的隐藏条目数，不论这次列没列出来：状态栏不显示隐藏文件时也要告诉用户有几个。
    pub(crate) hidden_entries: usize,
    /// 下一个新条目的编号（`DirectoryEntry::discovery_index`）：扫描时按下标编，之后变化新加的
    /// 接着往下编，删掉的号不再用。正在补信息的位图按编号记，所以编号不能随位置变。
    next_entry_id: usize,
}

impl ListingSource {
    /// `next_entry_id`：已经编到哪了（扫描结果的条目数）。
    pub(crate) fn new(
        resolver: DirectoryMetadataResolver,
        hidden_entries: usize,
        next_entry_id: usize,
    ) -> Self {
        Self {
            resolver,
            hidden_entries,
            next_entry_id,
        }
    }

    pub(crate) fn resolver(&self) -> &DirectoryMetadataResolver {
        &self.resolver
    }

    /// 给变化新加进列表的条目编号。
    pub(crate) fn number(&mut self, entry: DirectoryEntry) -> DirectoryEntry {
        let numbered = entry.with_discovery_index(self.next_entry_id);
        self.next_entry_id += 1;
        numbered
    }
}

/// 要在后台整表重排的那份列表（`resort_listing_command`）。排好回来时列表还是排之前那一版才换上。
#[derive(Debug, Clone)]
pub(crate) struct ListingResortRequest {
    pub(crate) context: DirectoryMetadataLoadContext,
    pub(crate) base_revision: u64,
    pub(crate) reason: ResortReason,
}

/// 为什么重排。
#[derive(Debug, Clone, Copy)]
pub(crate) enum ResortReason {
    /// 按大小、时间排的列表等的那次补文件信息补完了（列表还在等它才换上）。
    MetadataReady {
        request_generation: u64,
        field: SortField,
        direction: SortDirection,
    },
    /// 列表视图按大小排：文件夹按显示的大小排（刚读完、换了大小的显示方式）。
    FolderSizes,
}

/// 后台读完的目录：显示顺序的快照（按路径找的索引也已建好）和来源。界面线程只整体换上。
#[derive(Debug, Clone)]
pub(crate) struct PrebuiltDirectoryDiscovery {
    pub(crate) path: PathBuf,
    pub(crate) source: ListingSource,
    pub(crate) display_entries: DirectoryEntrySnapshot,
    /// 重读一个显示着的目录时：原来那份怎么对应到这份（选中跟着平移，不在界面线程逐个找）。
    pub(crate) replacement: Option<EntryEdit>,
    /// 根层分组显示时顺带算好的分组键（不在界面线程逐个看名字）。
    pub(crate) root_groups: Option<crate::root_groups::RootGroupKeys>,
}

impl PrebuiltDirectoryDiscovery {
    /// 在后台读目录时调用：按路径找条目的索引也在这里建好，界面线程第一次按路径找（悬停、选中）
    /// 不再现场建（10 万项要几十毫秒）。
    pub(crate) fn build(discovery: DirectoryDiscovery) -> Self {
        let DirectoryDiscovery {
            path,
            entries,
            order,
            metadata_resolver,
            hidden_entries,
            ..
        } = discovery;
        let display_entries = order
            .iter()
            .map(|index| entries[*index].display_entry().with_discovery_index(*index))
            .collect::<DirectoryEntrySnapshot>()
            .in_directory(&path);
        display_entries.build_path_index();
        Self {
            path,
            source: ListingSource::new(metadata_resolver, hidden_entries, entries.len()),
            display_entries,
            replacement: None,
            root_groups: None,
        }
    }

    /// 根层分组显示时另把分组键算好。
    pub(crate) fn with_root_groups(
        mut self,
        request: Option<crate::root_groups::RootGroupsRequest>,
    ) -> Self {
        self.root_groups = request.map(|request| request.compute(&self.display_entries));
        self
    }

    /// 重读显示着的 `shown`：另把它怎么对应到新列表算好。
    pub(crate) fn build_replacing(
        discovery: DirectoryDiscovery,
        shown: &DirectoryEntrySnapshot,
    ) -> Self {
        let mut prebuilt = Self::build(discovery);
        prebuilt.replacement = Some(prebuilt.display_entries.replacing(shown));
        prebuilt
    }
}
