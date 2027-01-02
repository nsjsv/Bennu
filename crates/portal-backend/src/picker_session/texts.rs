//! 窗口标题、一项都没有时的说明。

use bennu_localization::tr;

use super::{PickerLocation, PickerSession};

impl PickerSession {
    /// 窗口标题：调用方显式传入 title 则跟随，空缺时回落模式默认标题。
    /// 协议规定 title 仅作显示，不参与任何选择语义。
    pub(crate) fn window_title(&self) -> String {
        self.title()
            .map(str::to_string)
            .unwrap_or_else(|| self.kind().default_title())
    }

    /// 一项都没有时的说明（主程序同一句）。
    pub(crate) fn empty_message(&self) -> String {
        match self.location() {
            PickerLocation::Trash => tr!("Trash is empty"),
            PickerLocation::Directory(_) => tr!("This folder is empty"),
            PickerLocation::Search(_) => tr!("No search results"),
        }
    }
}
