//! 文件区的键（删除、全选、撤销）先让给拿着焦点的文字控件：状态机问窗口谁拿着焦点（[`TextFocus`]），
//! 照答复定这一下归谁。iced 外壳靠走一遍控件树回答（[`read_text_focus`]）。

use std::any::Any;

use bennu_theme::controls::FocusedTextControl;
use iced::advanced::widget as advanced_widget;
use iced::advanced::widget::operation::{Focusable, Operation, Outcome, TextInput};
use iced::Rectangle;

use crate::model::Message;
use crate::shortcuts::{FileContentKey, ShortcutAction};
use crate::ui_request::TextFocus;
use crate::view::rename_input_id;

/// 文件区的这个键交回什么：没有文字控件拿着焦点就归文件区；改名框里的撤销、重做是改名框自己的。
pub(super) fn route_by_text_focus(
    content_key: FileContentKey,
    focus: TextFocus,
) -> Option<Message> {
    match (focus, &content_key) {
        (TextFocus::NoText, _) => Some(Message::FileContentKeyRouted(content_key)),
        (TextFocus::Rename, FileContentKey::Action(ShortcutAction::Undo)) => {
            Some(Message::RenameInputUndoRequested)
        }
        (TextFocus::Rename, FileContentKey::Action(ShortcutAction::Redo)) => {
            Some(Message::RenameInputRedoRequested)
        }
        (TextFocus::Rename | TextFocus::Text, _) => None,
    }
}

/// iced 外壳：走一遍控件树看谁拿着焦点。
pub(super) fn read_text_focus() -> iced::Task<TextFocus> {
    advanced_widget::operate(TextFocusProbe::default())
}

struct FocusedWidget {
    state_address: usize,
    id: Option<advanced_widget::Id>,
}

#[derive(Default)]
struct TextFocusProbe {
    focused_widgets: Vec<FocusedWidget>,
    text_input_state_addresses: Vec<usize>,
    /// 多行文字控件（`TextEditor`）不报告“是文字输入”，靠 `bennu_theme::controls` 补报的标记认。
    text_control_focused: bool,
}

impl TextFocusProbe {
    fn focused_text_input(&self) -> Option<&FocusedWidget> {
        self.focused_widgets.iter().find(|focused_widget| {
            self.text_input_state_addresses
                .contains(&focused_widget.state_address)
        })
    }
}

impl Operation<TextFocus> for TextFocusProbe {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<TextFocus>)) {
        operate(self);
    }

    fn focusable(
        &mut self,
        id: Option<&advanced_widget::Id>,
        _bounds: Rectangle,
        state: &mut dyn Focusable,
    ) {
        if state.is_focused() {
            self.focused_widgets.push(FocusedWidget {
                state_address: widget_state_address(state),
                id: id.cloned(),
            });
        }
    }

    fn text_input(
        &mut self,
        _id: Option<&advanced_widget::Id>,
        _bounds: Rectangle,
        state: &mut dyn TextInput,
    ) {
        self.text_input_state_addresses
            .push(widget_state_address(state));
    }

    fn custom(
        &mut self,
        _id: Option<&advanced_widget::Id>,
        _bounds: Rectangle,
        state: &mut dyn Any,
    ) {
        self.text_control_focused |= state.is::<FocusedTextControl>();
    }

    fn finish(&self) -> Outcome<TextFocus> {
        let rename_id: advanced_widget::Id = rename_input_id().into();
        Outcome::Some(match self.focused_text_input() {
            Some(focused) if focused.id.as_ref() == Some(&rename_id) => TextFocus::Rename,
            Some(_) => TextFocus::Text,
            None if self.text_control_focused => TextFocus::Text,
            None => TextFocus::NoText,
        })
    }
}

fn widget_state_address<State: ?Sized>(state: &mut State) -> usize {
    // 同一输入框会以两个 trait 视图被访问，数据指针用于在回调顺序未知时关联同一份 widget 状态。
    std::ptr::from_mut(state).cast::<()>() as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct TextInputFocusProbe {
        focused: bool,
    }

    impl TextInput for TextInputFocusProbe {
        fn text(&self) -> &str {
            ""
        }

        fn move_cursor_to_front(&mut self) {}

        fn move_cursor_to_end(&mut self) {}

        fn move_cursor_to(&mut self, _position: usize) {}

        fn select_all(&mut self) {}

        fn select_range(&mut self, _start: usize, _end: usize) {}
    }

    impl Focusable for TextInputFocusProbe {
        fn is_focused(&self) -> bool {
            self.focused
        }

        fn focus(&mut self) {
            self.focused = true;
        }

        fn unfocus(&mut self) {
            self.focused = false;
        }
    }

    #[test]
    fn focused_text_input_consumes_file_shortcut_when_text_input_is_visited_first() {
        let mut operation = TextFocusProbe::default();
        let input_id: advanced_widget::Id = iced::widget::Id::new("focused-input").into();
        let mut input_probe = TextInputFocusProbe { focused: true };

        operation.text_input(Some(&input_id), Rectangle::default(), &mut input_probe);
        operation.focusable(Some(&input_id), Rectangle::default(), &mut input_probe);

        assert!(matches!(operation.finish(), Outcome::Some(TextFocus::Text)));
    }

    #[test]
    fn focused_text_input_consumes_file_shortcut_when_focusable_is_visited_first() {
        let mut operation = TextFocusProbe::default();
        let input_id: advanced_widget::Id = iced::widget::Id::new("focused-input").into();
        let mut input_probe = TextInputFocusProbe { focused: true };

        operation.focusable(Some(&input_id), Rectangle::default(), &mut input_probe);
        operation.text_input(Some(&input_id), Rectangle::default(), &mut input_probe);

        assert!(matches!(operation.finish(), Outcome::Some(TextFocus::Text)));
    }

    #[test]
    fn focused_text_input_without_id_still_consumes_file_shortcut() {
        let mut operation = TextFocusProbe::default();
        let mut input_probe = TextInputFocusProbe { focused: true };

        operation.text_input(None, Rectangle::default(), &mut input_probe);
        operation.focusable(None, Rectangle::default(), &mut input_probe);

        assert!(matches!(operation.finish(), Outcome::Some(TextFocus::Text)));
    }

    #[test]
    fn a_focused_rename_field_is_told_apart_from_other_text() {
        let rename_id: advanced_widget::Id = rename_input_id().into();
        let mut input_probe = TextInputFocusProbe { focused: true };
        let mut operation = TextFocusProbe::default();

        operation.text_input(Some(&rename_id), Rectangle::default(), &mut input_probe);
        operation.focusable(Some(&rename_id), Rectangle::default(), &mut input_probe);

        assert!(matches!(
            operation.finish(),
            Outcome::Some(TextFocus::Rename)
        ));
    }

    /// 文件区的键：没有文字控件拿着焦点才归文件区；改名框只留下撤销、重做给自己。
    #[test]
    fn file_keys_go_to_the_files_only_when_no_text_has_focus() {
        let undo = || FileContentKey::Action(ShortcutAction::Undo);
        let select_all = || FileContentKey::Action(ShortcutAction::SelectAll);
        assert!(matches!(
            route_by_text_focus(undo(), TextFocus::NoText),
            Some(Message::FileContentKeyRouted(FileContentKey::Action(
                ShortcutAction::Undo
            )))
        ));
        assert!(matches!(
            route_by_text_focus(undo(), TextFocus::Rename),
            Some(Message::RenameInputUndoRequested)
        ));
        assert!(matches!(
            route_by_text_focus(
                FileContentKey::Action(ShortcutAction::Redo),
                TextFocus::Rename
            ),
            Some(Message::RenameInputRedoRequested)
        ));
        assert!(route_by_text_focus(select_all(), TextFocus::Rename).is_none());
        assert!(route_by_text_focus(undo(), TextFocus::Text).is_none());
    }

    /// 聚焦只读文字：真实控件被 `TextFocusProbe` 走一遍，看它认不认。
    /// 空渲染器没有显卡也能量出控件，聚焦靠 operation 代替点击。
    fn focus_with_selectable_text(focused: bool) -> Outcome<TextFocus> {
        use bennu_theme::controls::{selectable_text, SelectableTextContent};
        use iced::advanced::widget::operation::{black_box, Focusable};
        use iced::advanced::widget::Tree;
        use iced::advanced::{layout, Layout};
        use iced::{Element, Size, Theme};

        struct FocusEverything;
        impl Operation for FocusEverything {
            fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
                operate(self);
            }
            fn focusable(
                &mut self,
                _id: Option<&advanced_widget::Id>,
                _bounds: Rectangle,
                state: &mut dyn Focusable,
            ) {
                state.focus();
            }
        }

        let content = SelectableTextContent::<()>::new("value");
        let mut element: Element<'_, (), Theme, ()> = selectable_text(&content, |_| ());
        let mut tree = Tree::new(&element);
        let limits = layout::Limits::new(Size::ZERO, Size::new(200.0, 120.0));
        let node = element.as_widget_mut().layout(&mut tree, &(), &limits);
        let layout = Layout::new(&node);
        if focused {
            element
                .as_widget_mut()
                .operate(&mut tree, layout, &(), &mut FocusEverything);
        }
        let mut operation = TextFocusProbe::default();
        element.as_widget_mut().operate(
            &mut tree,
            layout,
            &(),
            &mut black_box::<TextFocus, ()>(&mut operation),
        );
        operation.finish()
    }

    /// Ctrl+Z 这类编辑器不认、不会捕获的键：多行文字控件聚焦时也得留在文字里，不能落到文件撤销上。
    #[test]
    fn focused_selectable_text_counts_as_text_focus() {
        assert!(matches!(
            focus_with_selectable_text(true),
            Outcome::Some(TextFocus::Text)
        ));
        assert!(matches!(
            focus_with_selectable_text(false),
            Outcome::Some(TextFocus::NoText)
        ));
    }

    #[test]
    fn an_unfocused_text_input_leaves_keys_to_the_files() {
        let mut operation = TextFocusProbe::default();
        let input_id: advanced_widget::Id = iced::widget::Id::new("unfocused-input").into();
        let mut input_probe = TextInputFocusProbe::default();

        operation.text_input(Some(&input_id), Rectangle::default(), &mut input_probe);
        operation.focusable(Some(&input_id), Rectangle::default(), &mut input_probe);

        assert!(matches!(
            operation.finish(),
            Outcome::Some(TextFocus::NoText)
        ));
    }
}
