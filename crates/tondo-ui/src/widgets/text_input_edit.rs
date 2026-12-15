//! 输入框里改了字以后的事：交给应用、重排；剪切复制粘贴全选；粘贴、拖进来的东西插进去；多行里按排出来的行挪。

use tondo::{DisplayedText, Key, KeyInput, Transfer};

use super::{Lines, TextInput, TAKES};
use crate::widget::{Change, EventCx};
use crate::widgets::edit_menu::EditCommand;

impl<S: 'static> TextInput<S> {
    /// 编辑完：字变了重排、交给应用；只挪了光标、改了选中就不用重排。
    /// 剪切、复制、粘贴（读到了交回来，见 [`Event::Pasted`]）、全选：快捷键和右键菜单都走这里。
    pub(super) fn edit_command(&mut self, command: EditCommand, cx: &mut EventCx<'_, S>) {
        match command {
            EditCommand::Cut | EditCommand::Copy if self.edit.selection().is_some() => {
                cx.copy(Transfer::Text(self.edit.selected_text().to_owned()));
                if command == EditCommand::Cut {
                    self.edit.insert("");
                    self.edited(cx);
                }
            }
            EditCommand::Cut | EditCommand::Copy => {}
            EditCommand::Paste => cx.paste(TAKES),
            EditCommand::SelectAll => {
                self.edit.select_all();
                cx.select_primary(self.edit.selected_text());
                self.edited(cx);
            }
        }
    }

    pub(super) fn edited(&mut self, cx: &mut EventCx<'_, S>) {
        let shown = self.edit.displayed();
        // 字变了当场重排（字号、折行宽照上次排版的，换了的话排版时再排）：排好的字一直和框里的对得上，到下一帧
        // 之前输入法问光标在哪、指针按在哪个字上都答得上。原来留到排版，这之间答「没有光标」，平台当没有输入框、
        // 把输入法关了又开，输入法关的时候替按住的键补一个松开：长按删除只删一个字。还没排过的等排版。
        if let Some(shaped) = &mut self.shaped {
            if shaped.text.text() != shown.text {
                let old = shaped.reshape(cx.text(), &shown.text);
                self.motion
                    .typed(&old, shaped.preedit.clone(), &shaped.text);
                cx.invalidate(Change::LAYOUT);
            }
            self.retarget(shown);
        }
        cx.invalidate(Change::PAINT);
        self.motion.wake_caret(cx.caret_blink());
        if self.edit.text() != self.value {
            if let Some(action) = self.on_change.clone() {
                let text = self.edit.text().to_owned();
                cx.update(|app| action(app, text));
            }
        }
    }

    /// 显示内容跟上编辑（光标、选中、拼写），会动的跟着换目标。
    pub(super) fn retarget(&mut self, shown: DisplayedText) {
        let shaped = self.shaped.as_mut().expect("排过才跟");
        shaped.follow(shown);
        self.motion.aim(shaped, self.lines, self.has_focus);
    }

    /// 粘贴、拖进来的东西插到光标处：文件按路径一个一行；单行里的换行换成空格。
    pub(super) fn insert_transfer(&mut self, transfer: &Transfer) {
        let text = match transfer {
            Transfer::Text(text) => text.clone(),
            Transfer::Files(files) => files.join("\n"),
            // 粘贴、接住时只要文字和文件（`TAKES`），平台不会交图片过来。
            Transfer::Image { .. } => return,
        };
        let text = match self.lines {
            Lines::Single => text.replace(['\r', '\n'], " "),
            Lines::Multi { .. } => text,
        };
        self.edit.insert(&text);
    }

    /// 多行里的上下键、Home、End：按排出来的行挪（按着 Ctrl 的 Home、End 到全文的头尾，不归这里）。返回用掉没有。
    pub(super) fn move_by_line(&mut self, input: &KeyInput) -> bool {
        let (Lines::Multi { .. }, Some(shaped), false) =
            (self.lines, &self.shaped, input.modifiers.ctrl)
        else {
            return false;
        };
        let (key, extend) = (input.key, input.modifiers.shift);
        let cursor = self.edit.cursor();
        let caret = shaped.text.caret(cursor);
        let middle = caret.top + caret.height / 2.0;
        let target = match key {
            Key::Up | Key::Down => {
                let column = *self.column.get_or_insert(caret.x);
                shaped
                    .text
                    .vertical(cursor, if key == Key::Up { -1 } else { 1 }, column)
            }
            Key::Home => shaped.text.hit(0.0, middle),
            Key::End => shaped.text.hit(f32::MAX, middle),
            _ => return false,
        };
        if extend {
            self.edit.extend_to(target);
        } else {
            self.edit.place_cursor(target);
        }
        true
    }
}
