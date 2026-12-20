//! 文件区的键（删除、全选、撤销）先让给拿着焦点的文字控件：状态机问窗口谁拿着焦点（[`TextFocus`]），
//! 照答复定这一下归谁。Tondo 外壳的文字控件自己先处理键，到这里的都是没有文字焦点的。

use crate::model::Message;
use crate::shortcuts::FileContentKey;
use crate::ui_request::TextFocus;

/// 文件区的这个键交回什么：没有文字控件拿着焦点就归文件区；改名框里的撤销、重做是改名框自己的。
pub(super) fn route_by_text_focus(
    content_key: FileContentKey,
    focus: TextFocus,
) -> Option<Message> {
    match focus {
        TextFocus::NoText => Some(Message::FileContentKeyRouted(content_key)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shortcuts::ShortcutAction;

    #[test]
    fn file_keys_go_to_the_files_when_no_text_has_focus() {
        assert!(matches!(
            route_by_text_focus(
                FileContentKey::Action(ShortcutAction::Undo),
                TextFocus::NoText
            ),
            Some(Message::FileContentKeyRouted(FileContentKey::Action(
                ShortcutAction::Undo
            )))
        ));
    }
}
