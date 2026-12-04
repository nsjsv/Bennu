//! 由选中集合派生、每帧或每个事件都要问的数据：底栏和信息面板的选中统计、选中项的大小需求。
//!
//! 两者都按选中路径去条目里找，开销与选中个数成正比；全选 10 万项时每帧、每次悬停、每次滚动都
//! 重找一遍就成了幻灯片。所以都记住上次依据的条目（指纹）和处理到选中流水的哪一笔：条目没变时
//! 只处理之后加进来、拿掉的那几项，条目变了才整体重来。

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::Path;

use super::super::FileBrowser;
use crate::app::panes::BrowserPaneView;
use crate::model::{pane_entry, ExpandedDirectory};
use crate::selection_summary::{selection_summary, PaneSelectionSummary, SelectionSummaryKey};

impl FileBrowser {
    /// "按路径找到选中项的条目、给它们补文件信息"读到的全部状态（不含选中本身），算成一个数：
    /// 根层条目和它的扫描代号、展开目录（列表、多栏）或交互展开目录（图标）的条目与加载状态。
    /// 文件信息补上时条目快照不变，不在里面。
    pub(crate) fn selection_lookup_fingerprint(&self, pane: BrowserPaneView<'_>) -> u64 {
        let mut hasher = DefaultHasher::new();
        (
            pane.entries.revision(),
            std::mem::discriminant(&pane.view_mode),
            pane.directory_discovery.is_some(),
            self.pane_by_id(pane.id)
                .map(|pane| pane.directory_load_generation),
        )
            .hash(&mut hasher);
        // 两张表都按项相加，与遍历顺序无关。
        hasher.write_u64(
            pane.expanded_directories
                .iter()
                .map(|(path, directory)| expanded_lookup_hash(path, directory, true))
                .fold(0, u64::wrapping_add),
        );
        let icon_expansion = self.pane_icon_expansion(pane.id, pane.current_directory());
        hasher.write_u64(
            icon_expansion
                .into_iter()
                .flat_map(|expansion| expansion.directories())
                .map(|(path, directory)| {
                    expanded_lookup_hash(path, &directory.contents, directory.is_interactive())
                })
                .fold(0, u64::wrapping_add),
        );
        hasher.finish()
    }

    /// 窗格底部选中统计。按选中路径去找条目,范围与各视图的操作可见集同源:
    /// 列表/多栏是直接条目+展开子条目,图标是直接条目+交互展开子条目,
    /// 保证底栏数字与删除/复制等操作作用范围一致;已离开窗格的选中路径不计。
    pub(crate) fn pane_selection_summary(
        &self,
        pane: BrowserPaneView<'_>,
    ) -> Option<PaneSelectionSummary> {
        let icon_expansion = self.pane_icon_expansion(pane.id, pane.current_directory());
        let key = SelectionSummaryKey {
            lookup: self.selection_lookup_fingerprint(pane),
            entry_metadata_revision: self.entry_metadata_revision,
        };
        let entry_of = |path: &Path| {
            pane_entry(
                pane.entries,
                pane.view_mode,
                pane.expanded_directories,
                icon_expansion,
                path,
            )
        };
        let summary = selection_summary(pane.selection_summary, key, pane.selected_paths, entry_of);
        (!summary.is_empty()).then_some(summary)
    }
}

/// 一个展开目录里影响"找条目、补信息"的状态：条目、能不能交互、加载状态和代号、有没有扫描结果。
fn expanded_lookup_hash(path: &Path, directory: &ExpandedDirectory, interactive: bool) -> u64 {
    let mut hasher = DefaultHasher::new();
    (
        path,
        directory.entries.revision(),
        interactive,
        std::mem::discriminant(&directory.status),
        directory.load_generation,
        directory.directory_discovery.is_some(),
    )
        .hash(&mut hasher);
    hasher.finish()
}
