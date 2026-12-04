//! 正在补的文件信息：按（目录, 要补哪种信息）分组记条目下标，同一条不重复请求。
//!
//! 原来每个下标一个键、每个键各拷一份目录路径。按大小排序、状态栏总大小都要补整个目录，
//! 10 万个条目就是 10 万份路径，请求落地时再逐个拷一遍去删。

use std::collections::HashMap;

use file_core::DirectoryMetadataRequirement;

use crate::model::{BrowserPaneId, DirectoryMetadataLoadContext, SelectionMark};

#[derive(Debug, Default)]
pub(super) struct DirectoryMetadataInFlight {
    targets: HashMap<(DirectoryMetadataLoadContext, DirectoryMetadataRequirement), IndexBits>,
    /// 每个窗格上次发出选中项需求时依据的条目（`selection_lookup_fingerprint`）和处理到选中流水的
    /// 哪一笔。悬停、滚动、选择都会走到选中项的需求：条目没变时只看之后新加进来的选中项。
    selected_demands: HashMap<BrowserPaneId, (u64, SelectionMark)>,
}

impl DirectoryMetadataInFlight {
    /// 记下要补的下标，返回之前没在补的那些（同一批里重复的只留一个）。
    pub(super) fn start(
        &mut self,
        context: &DirectoryMetadataLoadContext,
        requirement: DirectoryMetadataRequirement,
        indices: impl IntoIterator<Item = usize>,
    ) -> Vec<usize> {
        let key = (context.clone(), requirement);
        let in_flight = self.targets.entry(key.clone()).or_default();
        let started = indices
            .into_iter()
            .filter(|index| in_flight.insert(*index))
            .collect();
        if in_flight.is_empty() {
            self.targets.remove(&key);
        }
        started
    }

    pub(super) fn finish(
        &mut self,
        context: &DirectoryMetadataLoadContext,
        requirement: DirectoryMetadataRequirement,
        indices: &[usize],
    ) {
        let key = (context.clone(), requirement);
        let Some(in_flight) = self.targets.get_mut(&key) else {
            return;
        };
        for index in indices {
            in_flight.remove(*index);
        }
        if in_flight.is_empty() {
            self.targets.remove(&key);
        }
    }

    pub(super) fn forget_pane(&mut self, pane_id: BrowserPaneId) {
        self.targets
            .retain(|(context, _), _| context.pane_id() != pane_id);
        self.selected_demands.remove(&pane_id);
    }

    pub(super) fn clear(&mut self) {
        self.targets.clear();
        self.selected_demands.clear();
    }

    /// 窗格上次发出选中项需求时依据的条目和流水位置。
    pub(super) fn selected_demand(&self, pane_id: BrowserPaneId) -> Option<(u64, SelectionMark)> {
        self.selected_demands.get(&pane_id).copied()
    }

    pub(super) fn note_selected_demand(
        &mut self,
        pane_id: BrowserPaneId,
        lookup: u64,
        mark: SelectionMark,
    ) {
        self.selected_demands.insert(pane_id, (lookup, mark));
    }

    /// 窗格有请求没补成（取消、读失败）：那些条目还在等，下一次触发时重新发出选中项的需求。
    pub(super) fn forget_selected_demand(&mut self, pane_id: BrowserPaneId) {
        self.selected_demands.remove(&pane_id);
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.targets.values().map(IndexBits::len).sum()
    }

    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.targets.is_empty()
    }

    #[cfg(test)]
    pub(super) fn iter(&self) -> impl Iterator<Item = InFlightTarget<'_>> {
        self.targets
            .iter()
            .flat_map(|((context, requirement), indices)| {
                indices.iter().map(move |index| InFlightTarget {
                    context,
                    requirement: *requirement,
                    index,
                })
            })
    }
}

/// 一组条目下标，按位记：状态栏要整个目录的文件信息时一次就是 10 万个下标，记下、去掉都只是
/// 置位，不逐个哈希（原来用哈希集合，目录一读完界面线程就要卡几毫秒）。
#[derive(Debug, Default)]
struct IndexBits {
    words: Vec<u64>,
    count: usize,
}

impl IndexBits {
    /// 原来不在时返回 true。
    fn insert(&mut self, index: usize) -> bool {
        let word = index / 64;
        if word >= self.words.len() {
            self.words.resize(word + 1, 0);
        }
        let bit = 1 << (index % 64);
        if self.words[word] & bit != 0 {
            return false;
        }
        self.words[word] |= bit;
        self.count += 1;
        true
    }

    fn remove(&mut self, index: usize) {
        let bit = 1 << (index % 64);
        if let Some(word) = self
            .words
            .get_mut(index / 64)
            .filter(|word| **word & bit != 0)
        {
            *word &= !bit;
            self.count -= 1;
        }
    }

    fn is_empty(&self) -> bool {
        self.count == 0
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.count
    }

    #[cfg(test)]
    fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.words
            .iter()
            .enumerate()
            .flat_map(|(word_index, word)| {
                (0..64)
                    .filter(move |bit| word & (1 << bit) != 0)
                    .map(move |bit| word_index * 64 + bit)
            })
    }
}

/// 一个正在补的条目（测试检查用）。
#[cfg(test)]
pub(super) struct InFlightTarget<'a> {
    pub(super) context: &'a DirectoryMetadataLoadContext,
    pub(super) requirement: DirectoryMetadataRequirement,
    pub(super) index: usize,
}
