use crate::actions::ActionId;
use crate::shortcuts::{ShortcutAction, ShortcutTarget};

/// 双击文件区空白处执行什么。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BlankDoubleClick {
    Nothing,
    Run(ShortcutTarget),
}

/// 存储名；内置命令、动作的存储名和快捷键设置同一套，都不叫这个。
const NOTHING_CONFIG_VALUE: &str = "none";

impl BlankDoubleClick {
    /// 用户 2026-12-10 定。
    pub(crate) const DEFAULT: Self = Self::Run(ShortcutTarget::Builtin(ShortcutAction::NavigateUp));

    /// 设置里能挑的内置命令。不放删除、剪切、粘贴、改名这类动已有文件的：多栏里单击子目录栏的
    /// 空白会选中那个目录，双击误触就会作用到它；新建文件夹、文件只多出一个能撤销的新东西。
    pub(crate) fn offers(action: ShortcutAction) -> bool {
        use ShortcutAction as A;
        matches!(
            action,
            A::NavigateBack
                | A::NavigateForward
                | A::NavigateUp
                | A::NavigateHome
                | A::Refresh
                | A::ToggleHiddenFiles
                | A::NewFolder
                | A::NewFile
                | A::SelectAll
                | A::NewTab
                | A::NewWindow
                | A::ToggleSplit
                | A::TogglePreviewPanel
                | A::ToggleInfoPanel
                | A::ToggleFolderTreePanel
                | A::ToggleTerminal
                | A::OpenExternalTerminal
                | A::ToggleSidebar
        )
    }

    pub(crate) fn config_value(&self) -> String {
        match self {
            Self::Nothing => NOTHING_CONFIG_VALUE.to_owned(),
            Self::Run(ShortcutTarget::Builtin(action)) => action.config_key().to_owned(),
            Self::Run(ShortcutTarget::Action(id)) => id.config_key(),
        }
    }

    /// 不认识的名字、不在清单里的内置命令都是 `None`。动作只看名字的写法：文件不在了也留着，
    /// 双击时什么都不做，文件回来又能用。
    pub(crate) fn from_config_value(value: &str) -> Option<Self> {
        if value == NOTHING_CONFIG_VALUE {
            return Some(Self::Nothing);
        }
        let target = ActionId::from_config_key(value)
            .map(ShortcutTarget::Action)
            .or_else(|| {
                ShortcutAction::from_config_key(value)
                    .filter(|action| Self::offers(*action))
                    .map(ShortcutTarget::Builtin)
            })?;
        Some(Self::Run(target))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_double_click_reads_back_what_it_stored() {
        let offered = ShortcutAction::all()
            .iter()
            .copied()
            .filter(|action| BlankDoubleClick::offers(*action))
            .map(|action| BlankDoubleClick::Run(action.into()));
        let action =
            BlankDoubleClick::Run(ShortcutTarget::Action(ActionId::from_file_stem("compress")));
        for choice in offered.chain([BlankDoubleClick::Nothing, action]) {
            assert_eq!(
                BlankDoubleClick::from_config_value(&choice.config_value()),
                Some(choice)
            );
        }
    }

    #[test]
    fn blank_double_click_rejects_unknown_names_and_commands_that_touch_files() {
        for value in ["nonsense", "", "delete", "paste", "rename_selected"] {
            assert_eq!(BlankDoubleClick::from_config_value(value), None, "{value}");
        }
    }
}
