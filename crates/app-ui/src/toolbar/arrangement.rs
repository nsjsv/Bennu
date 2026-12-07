//! 一条栏这一刻画成几行、每行放哪些项：用户排了几行就是几行，编辑时只有一行的栏下面多一条
//! 加第二行用的空行。窗口窄时不折行：地址栏先缩到最窄，再把按钮从后往前收进「»」（用户
//! 2026-12-07：「如果是两排的话就不要换行了」；工具栏窄了缩输入框、收「»」，不折行）。
//! 高度要给窗格区起点、悬浮安全区、右侧停靠区共用，所以由状态推出来，不等排版。

use bennu_theme::segmented_buttons::{SEGMENT_TRACK_INSET, SEGMENT_WIDTH};

use std::ops::Range;

use super::strip_arrange::{SlotKind, StripMetrics};
use super::{ToolbarItem, ToolbarRow};

/// 顶部的尺寸约定：分段按钮组之间、和别的控件之间都空 8（和自定义之前的那一行一样）。
pub(crate) const TOP_METRICS: StripMetrics = StripMetrics {
    cluster_spacing: 8.0,
    run_inset: SEGMENT_TRACK_INSET,
    overflow_width: SEGMENT_WIDTH,
};

/// 地址栏最窄多宽：再窄路径就只剩一两段。
pub(crate) const ADDRESS_BAR_MIN_WIDTH: f32 = 200.0;

/// 一条栏画成的一行放哪些项。项按它在这条栏各项（`slots`）里的位置认。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RowItems {
    /// 整条只有一行。
    All,
    /// 用户排的两行之一：`slots` 里这一段。
    Span {
        row: ToolbarRow,
        slots: Range<usize>,
    },
    /// 编辑时只有一行的栏下面那条空行：放进来就有了第二行。
    NewRow,
}

impl RowItems {
    /// 放进这一行的项进布局的哪一行。
    pub(crate) fn lands_in(&self) -> ToolbarRow {
        match self {
            Self::Span { row, .. } => *row,
            Self::NewRow => ToolbarRow::Second,
            Self::All => ToolbarRow::First,
        }
    }

    /// `slots` 里第 `position` 个在不在这一行画。
    pub(crate) fn holds(&self, position: usize) -> bool {
        match self {
            Self::All => true,
            Self::Span { slots, .. } => slots.contains(&position),
            Self::NewRow => false,
        }
    }
}

/// 一条栏画成的行：用户排了第二行就是两行，否则一行。
pub(crate) fn user_rows(second_row: Option<usize>) -> Vec<RowItems> {
    match second_row {
        Some(start) => vec![
            RowItems::Span {
                row: ToolbarRow::First,
                slots: 0..start,
            },
            // 临时叫出来的地址栏、搜索框接在各项后面，落在第二行末尾。
            RowItems::Span {
                row: ToolbarRow::Second,
                slots: start..usize::MAX,
            },
        ],
        None => vec![RowItems::All],
    }
}

pub(crate) fn slot_kind(item: &ToolbarItem) -> SlotKind {
    match item {
        ToolbarItem::Button(_)
        | ToolbarItem::TerminalDrawer
        | ToolbarItem::LocalSend
        | ToolbarItem::LocalSendDevice(_) => SlotKind::Button,
        ToolbarItem::AddressBar => SlotKind::Field {
            min: ADDRESS_BAR_MIN_WIDTH,
        },
        ToolbarItem::SearchBox => SlotKind::Fixed,
        ToolbarItem::SelectionSummary | ToolbarItem::KeyboardStatus => SlotKind::Text,
        ToolbarItem::Separator => SlotKind::Break,
        ToolbarItem::FlexibleSpace => SlotKind::Flex { min: 0.0 },
    }
}

/// 编辑时分隔和弹性空白平时看不见，要画成看得见、抓得住的一格；其余和平时一样。
pub(crate) fn editing_slot_kind(item: &ToolbarItem) -> SlotKind {
    match item {
        ToolbarItem::Separator => SlotKind::Fixed,
        ToolbarItem::FlexibleSpace => SlotKind::Flex {
            min: EDITING_FLEXIBLE_SPACE_MIN_WIDTH,
        },
        other => slot_kind(other),
    }
}

/// 编辑时弹性空白至少这么宽。
pub(crate) const EDITING_FLEXIBLE_SPACE_MIN_WIDTH: f32 = 40.0;
/// 编辑时分隔画成的那一格的宽度（中间一条竖线）。
pub(crate) const EDITING_SEPARATOR_WIDTH: f32 = 12.0;

#[cfg(test)]
#[path = "arrangement_tests.rs"]
mod tests;
