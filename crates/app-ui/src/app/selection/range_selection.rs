//! Shift 范围选择（Shift+点击、Shift+移动键、拖选）。
//!
//! 按住 Shift 连按方向键、拖选时每一步只挪动终点：记住上一次选完的范围，下一次从同一个锚点改
//! 终点、期间选中和那一串项都没被别处改过时，只增删两次范围的差。原来每一步都把整个范围重选一遍，
//! 全选 10 万项后按 Shift+↑ 每次几十毫秒。

use std::path::{Path, PathBuf};

use super::super::FileBrowser;

/// 上一次选完的范围。
#[derive(Debug, Clone, Copy)]
pub(crate) struct AppliedRange {
    /// 选完以后选中集合的版本号：之后被别处改过就对不上。
    selection_revision: u64,
    /// 那一串项的身份（见 `RangeSource::identity`）：增删、重排之后下标就不能比了。
    order: u64,
    anchor: usize,
    end: usize,
    /// 按住 Ctrl 的范围只加不减。
    preserves_existing: bool,
}

impl FileBrowser {
    /// 选中 `anchor` 到 `target` 的范围；`preserve_existing` 时保留原来的选中（只加不减）。
    /// 两头不在同一串里时只选 `target`。
    pub(super) fn apply_range(&mut self, anchor: &Path, target: &Path, preserve_existing: bool) {
        let previous = self.applied_range.take();
        let Some((anchor_position, end, source)) = self.range_positions(anchor, target) else {
            let selected = &mut self.tab_mut().selected_paths;
            if !preserve_existing {
                selected.clear();
            }
            selected.insert(target.to_path_buf());
            return;
        };
        let order = source.identity();
        let span = |end: usize| anchor_position.min(end)..anchor_position.max(end) + 1;
        let continued = previous.filter(|previous| {
            previous.selection_revision == self.tab().selected_paths.revision()
                && previous.order == order
                && previous.anchor == anchor_position
                && previous.preserves_existing == preserve_existing
        });
        let (added, removed) = match continued {
            Some(previous) => {
                let (old, new) = (span(previous.end), span(end));
                let added = [
                    new.start..old.start.min(new.end),
                    old.end.max(new.start)..new.end,
                ];
                let removed = [
                    old.start..new.start.min(old.end),
                    new.end.max(old.start)..old.end,
                ];
                (
                    source.index_batches(added.into_iter().flatten()),
                    if preserve_existing {
                        Vec::new()
                    } else {
                        source.index_batches(removed.into_iter().flatten())
                    },
                )
            }
            None => (source.index_batches(span(end)), Vec::new()),
        };
        let selected = &mut self.tab_mut().selected_paths;
        if continued.is_none() && !preserve_existing {
            selected.clear();
        }
        for (entries, indices) in removed {
            selected.deselect_indices(&entries, indices);
        }
        for (entries, indices) in added {
            selected.select_indices(&entries, indices);
        }
        self.applied_range = Some(AppliedRange {
            selection_revision: self.tab().selected_paths.revision(),
            order,
            anchor: anchor_position,
            end,
            preserves_existing: preserve_existing,
        });
    }

    /// Shift+点击、Shift+移动键：选中范围、焦点落到目标。返回实际用的锚点（图标、多栏的范围
    /// 只在一个目录里，锚点在别的目录时从目标起）。
    pub(super) fn select_range(
        &mut self,
        anchor: PathBuf,
        target: PathBuf,
        preserve_existing: bool,
    ) -> PathBuf {
        let effective_anchor =
            if self.range_selection_confined_to_directory() && anchor.parent() != target.parent() {
                target.clone()
            } else {
                anchor
            };
        self.apply_range(&effective_anchor, &target, preserve_existing);
        self.focus_path(target);
        effective_anchor
    }

    pub(super) fn select_drag_range(
        &mut self,
        anchor: PathBuf,
        target: PathBuf,
        preserve_existing: bool,
    ) {
        self.apply_range(&anchor, &target, preserve_existing);
    }
}
