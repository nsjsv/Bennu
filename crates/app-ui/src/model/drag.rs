use super::SplitRegion;

/// 从标签条里拉出来的那个标签；拉回去、松手就没了。
#[derive(Debug, Clone)]
pub(crate) struct PulledTab {
    pub(crate) source_pane_id: super::BrowserPaneId,
    pub(crate) tab_id: usize,
    /// 现在松手分到哪一边；停在分不了的地方时没有。
    pub(crate) lands: Option<SplitRegion>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SidebarBookmarkDropSlot {
    Insert { index: usize },
}
