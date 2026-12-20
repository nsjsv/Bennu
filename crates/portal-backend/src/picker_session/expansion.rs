//! 目录展开/收起动画（访达列表语义）：动画进度推进、行级联同步与
//! 收起完成后的行重建。独立成文件控制 mod.rs 的行数。

use file_core::entry::DirectoryEntry;

use super::{DirectoryListing, PickerSession};

/// 扁平化后的可见行：根条目与已展开子级按深度排列。行模型与展开
/// 动画字段（height/expand_progress）同属行几何语义，放本模块。
pub(crate) struct PickerRow {
    pub(crate) entry: DirectoryEntry,
    pub(crate) depth: usize,
    /// 本行自身高度比例：祖先展开进度的级联（本行不裁自己），驱动
    /// 行高裁剪动画；根行恒 1.0。
    pub(crate) height_progress: f32,
    /// 本行目录自身的展开动画进度（0=未展开，1=完全展开），驱动
    /// 箭头旋转；非目录或未展开行恒 0。
    pub(crate) expand_progress: f32,
}

/// 一个已展开目录的子内容（访达语义：子级按父深度 +1 缩进）。
pub(crate) struct ExpansionState {
    pub(crate) listing: DirectoryListing,
    /// 收起动画播放中：子行保留在行列表里缩回，播完才真正移除。
    pub(crate) is_collapsing: bool,
    /// 0.0→1.0 展开；1.0→0.0 收起。与 listing 解耦：扫描完成前后
    /// 动画都独立推进。
    pub(crate) animation_progress: f32,
}

impl PickerSession {
    /// 行动画字段同步：行序即 DFS 序，用深度栈维护祖先级联进度，
    /// 避免每帧重建行列表（refresh_rows 会克隆全部条目）。
    pub(crate) fn sync_row_animation(&mut self) {
        let mut ancestors: Vec<(usize, f32)> = Vec::new();
        for row in self.rows.iter_mut() {
            while ancestors
                .last()
                .is_some_and(|(depth, _)| *depth >= row.depth)
            {
                ancestors.pop();
            }
            row.height_progress = ancestors.last().map_or(1.0, |(_, progress)| *progress);
            if let Some(state) = self.expansions.get(row.entry.path()) {
                row.expand_progress = state.animation_progress;
                ancestors.push((row.depth, state.animation_progress));
            } else {
                row.expand_progress = 0.0;
            }
        }
    }
}
