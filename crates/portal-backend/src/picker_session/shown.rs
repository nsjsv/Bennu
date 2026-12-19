//! Tondo 版窗口的列表自己虚拟化，它告诉会话这会儿生成了哪几项（看得见的加上下多生成的几行），不报滚动位置。
//! 缩略图和扩展属性就照这几项排；iced 版照旧按滚动位置算（`schedule_visible_thumbnails` 先看有没有位置）。

use std::collections::HashMap;
use std::ops::Range;

use super::PickerSession;

/// 各个列表最近一次说生成了哪几项：`list` 是列表或大图（这两种同一时间只有一个），`lanes` 按栏序号。
#[derive(Debug, Default)]
pub(super) struct ShownRanges {
    list: Option<Range<usize>>,
    lanes: HashMap<usize, Range<usize>>,
}

impl ShownRanges {
    /// 列表或大图生成的几项，夹到 `count` 以内；空了算没有。
    pub(super) fn list(&self, count: usize) -> Option<(usize, usize)> {
        Self::clamped(self.list.as_ref()?, count)
    }

    pub(super) fn lane(&self, lane: usize, count: usize) -> Option<(usize, usize)> {
        Self::clamped(self.lanes.get(&lane)?, count)
    }

    /// 右边的栏换了内容：它们之前说的几项不作数。
    pub(super) fn forget_lanes_after(&mut self, lane: usize) {
        self.lanes.retain(|each, _| *each <= lane);
    }

    /// 换了目录：之前说的几项对新的行不作数，等列表重新说。
    pub(super) fn clear(&mut self) {
        self.list = None;
        self.lanes.clear();
    }

    fn clamped(shown: &Range<usize>, count: usize) -> Option<(usize, usize)> {
        let end = shown.end.min(count);
        (shown.start < end).then(|| (shown.start, end - 1))
    }
}

impl PickerSession {
    /// `lane` 为 `None` 时是列表或大图，否则是多栏的第几栏。
    pub(super) fn entries_shown(&mut self, lane: Option<usize>, shown: Range<usize>) {
        match lane {
            None => self.shown.list = Some(shown),
            Some(lane) => {
                self.shown.lanes.insert(lane, shown);
            }
        }
        self.schedule_visible_thumbnails();
    }
}
