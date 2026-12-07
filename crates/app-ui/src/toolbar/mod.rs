//! 主窗口上下两条可自定义的工具栏：摆什么（`layout`）、换了什么图标（`icons`）、顶部排一行
//! 还是两行（`arrangement`）、一条里怎么排（`strip_arrange`）、排好的那一条控件（`strip`）。

mod arrangement;
mod icons;
mod layout;
mod strip;
mod strip_arrange;
mod strip_editing;

pub(crate) use arrangement::{
    editing_slot_kind, slot_kind, user_rows, RowItems, ADDRESS_BAR_MIN_WIDTH,
    EDITING_FLEXIBLE_SPACE_MIN_WIDTH, EDITING_SEPARATOR_WIDTH, TOP_METRICS,
};
pub(crate) use icons::{
    symbol_from_name, symbol_name, ToolbarIcon, ToolbarIcons, PICKABLE_SYMBOLS,
};
pub(crate) use layout::{ToolbarBar, ToolbarItem, ToolbarLayout, ToolbarRow};
pub(crate) use strip::{StripLook, ToolbarStrip};
pub(crate) use strip_arrange::{SlotKind, StripMetrics};
pub(crate) use strip_editing::StripEditing;
