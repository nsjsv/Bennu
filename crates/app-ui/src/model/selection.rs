use std::ops::Range;

/// 列表里选中的：标签现在的条目（`entries`）里第几项。
#[derive(Debug, Clone, Default)]
pub(crate) struct ListSelection {
    pub(crate) ranges: Vec<Range<usize>>,
    /// Shift 连选从哪个起。
    pub(crate) anchor: Option<usize>,
    /// 键盘焦点在哪个。
    pub(crate) cursor: Option<usize>,
}
