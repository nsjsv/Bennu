use unicode_segmentation::UnicodeSegmentation;

use crate::{ImeInput, Key, KeyInput};

/// 输入法正在拼、还没上屏的文字。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Preedit {
    pub text: String,
    /// 输入法标出的范围（字节）：两端相等是光标，不等是高亮的一段（拼音输入法常把整段拼写
    /// 标出来）。光标画在范围的末端；输入法不给时画在拼写末尾。
    pub cursor: Option<(usize, usize)>,
}

/// 输入框（单行、多行）里的文字、光标和选中的一段。光标按字素（用户眼里的一个字）移动和删除，
/// 不会把一个带声调的字母、一个表情拆成两半。
#[derive(Clone, Debug, Default)]
pub struct TextEdit {
    text: String,
    /// 字节位置，总落在字素边界上。
    cursor: usize,
    /// 选中那一段的另一头（拖、按住 Shift 挪时不动的那头）；和光标一样时就是没选中。
    anchor: Option<usize>,
    preedit: Option<Preedit>,
}

/// 输入框里实际显示的内容：已有文字中间插着拼写。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplayedText {
    pub text: String,
    /// 光标在 `text` 里的字节位置。
    pub cursor: usize,
    /// 拼写在 `text` 里的字节范围，画下划线用。
    pub preedit: Option<std::ops::Range<usize>>,
    /// 选中的那一段（正在拼字时没有）。
    pub selection: Option<std::ops::Range<usize>>,
}

impl TextEdit {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// 选中的那一段（空的不算）。
    pub fn selection(&self) -> Option<std::ops::Range<usize>> {
        let anchor = self.anchor?;
        (anchor != self.cursor).then(|| anchor.min(self.cursor)..anchor.max(self.cursor))
    }

    pub fn selected_text(&self) -> &str {
        self.selection().map_or("", |range| &self.text[range])
    }

    pub fn preedit(&self) -> Option<&Preedit> {
        self.preedit.as_ref()
    }

    /// 整个换掉（应用改了输入框里的值）：光标放到末尾，正在拼的、选中的丢掉。
    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.cursor = self.text.len();
        self.anchor = None;
        self.preedit = None;
    }

    /// 光标放到 `byte` 那里（点在字中间时落到这个字的开头），不选中。
    pub fn place_cursor(&mut self, byte: usize) {
        self.anchor = None;
        self.cursor = self.snap(byte);
    }

    /// 光标挪到 `byte`，原来的位置留作选中的另一头（拖着选、按住 Shift 挪）。
    pub fn extend_to(&mut self, byte: usize) {
        self.anchor = Some(self.anchor.unwrap_or(self.cursor));
        self.cursor = self.snap(byte);
    }

    /// 选中 `range`，光标在后头。
    pub fn select(&mut self, range: std::ops::Range<usize>) {
        self.anchor = Some(self.snap(range.start));
        self.cursor = self.snap(range.end);
    }

    pub fn select_all(&mut self) {
        self.select(0..self.text.len());
    }

    /// 落到不晚于 `byte` 的字素边界上。
    fn snap(&self, byte: usize) -> usize {
        let byte = byte.min(self.text.len());
        if byte == self.text.len() {
            return byte;
        }
        self.text
            .grapheme_indices(true)
            .map(|(index, _)| index)
            .take_while(|index| *index <= byte)
            .last()
            .unwrap_or(0)
    }

    /// 编辑键和打出的字。按住 Shift 挪光标是选；Ctrl+A 全选。返回用掉没有：Tab、Esc、回车
    /// 这些留给别人。
    pub fn key(&mut self, input: &KeyInput) -> bool {
        let modifiers = input.modifiers;
        let target = match input.key {
            Key::Backspace => {
                return self.erase(|edit| edit.previous_boundary().map(|start| start..edit.cursor))
            }
            Key::Delete => {
                return self.erase(|edit| edit.next_boundary().map(|end| edit.cursor..end))
            }
            // 选中时不按 Shift 往左右挪：光标落到选中那段的这一头，不再多挪一个字。
            Key::Left => match self.selection().filter(|_| !modifiers.shift) {
                Some(range) => range.start,
                None => self.previous_boundary().unwrap_or(self.cursor),
            },
            Key::Right => match self.selection().filter(|_| !modifiers.shift) {
                Some(range) => range.end,
                None => self.next_boundary().unwrap_or(self.cursor),
            },
            Key::Home => 0,
            Key::End => self.text.len(),
            _ if modifiers.ctrl && input.text.as_deref() == Some("a") => {
                self.select_all();
                return true;
            }
            _ => match input
                .text
                .as_deref()
                .filter(|_| !modifiers.ctrl && !modifiers.alt)
            {
                Some(typed) => {
                    self.insert(typed);
                    return true;
                }
                None => return false,
            },
        };
        if modifiers.shift {
            self.extend_to(target);
        } else {
            self.place_cursor(target);
        }
        true
    }

    /// 删掉选中的一段；没选中就删 `around` 给的那一段（光标前、后一个字）。
    fn erase(&mut self, around: impl FnOnce(&Self) -> Option<std::ops::Range<usize>>) -> bool {
        if let Some(range) = self.selection().or_else(|| around(self)) {
            self.text.replace_range(range.clone(), "");
            self.cursor = range.start;
        }
        self.anchor = None;
        true
    }

    /// 输入法的一次更新。
    pub fn ime(&mut self, input: ImeInput) {
        match input {
            ImeInput::DeleteSurrounding { before, after } => self.delete_surrounding(before, after),
            ImeInput::Commit(text) => self.insert(&text),
            ImeInput::Preedit(preedit) => self.set_preedit(preedit),
        }
    }

    /// 在光标处插入（选中了一段就换掉它）。
    pub fn insert(&mut self, inserted: &str) {
        if let Some(range) = self.selection() {
            self.text.replace_range(range.clone(), "");
            self.cursor = range.start;
        }
        self.anchor = None;
        self.text.insert_str(self.cursor, inserted);
        self.cursor += inserted.len();
    }

    /// 开始拼字时选中的那段先删掉：拼出来的字换掉它。
    pub fn set_preedit(&mut self, preedit: Option<Preedit>) {
        let preedit = preedit.filter(|preedit| !preedit.text.is_empty());
        if preedit.is_some() {
            if let Some(range) = self.selection() {
                self.text.replace_range(range.clone(), "");
                self.cursor = range.start;
            }
            self.anchor = None;
        }
        self.preedit = preedit;
    }

    /// 输入法要求删掉光标前后若干字节（按 UTF-8 计）。越界或落在字符中间的部分收到最近的
    /// 字符边界，不让输入法把字符串删坏。
    pub fn delete_surrounding(&mut self, before: usize, after: usize) {
        let mut start = self.cursor.saturating_sub(before);
        while !self.text.is_char_boundary(start) {
            start -= 1;
        }
        let mut end = (self.cursor + after).min(self.text.len());
        while !self.text.is_char_boundary(end) {
            end += 1;
        }
        self.text.replace_range(start..end, "");
        self.cursor = start;
        self.anchor = None;
    }

    pub fn displayed(&self) -> DisplayedText {
        let Some(preedit) = &self.preedit else {
            return DisplayedText {
                text: self.text.clone(),
                cursor: self.cursor,
                preedit: None,
                selection: self.selection(),
            };
        };
        let mut text = String::with_capacity(self.text.len() + preedit.text.len());
        text.push_str(&self.text[..self.cursor]);
        text.push_str(&preedit.text);
        text.push_str(&self.text[self.cursor..]);
        let preedit_range = self.cursor..self.cursor + preedit.text.len();
        let cursor_in_preedit = preedit
            .cursor
            .map(|(_, end)| end.min(preedit.text.len()))
            .unwrap_or(preedit.text.len());
        DisplayedText {
            text,
            cursor: self.cursor + cursor_in_preedit,
            preedit: Some(preedit_range),
            selection: None,
        }
    }

    fn previous_boundary(&self) -> Option<usize> {
        self.text[..self.cursor]
            .grapheme_indices(true)
            .next_back()
            .map(|(index, _)| index)
    }

    fn next_boundary(&self) -> Option<usize> {
        self.text[self.cursor..]
            .graphemes(true)
            .next()
            .map(|grapheme| self.cursor + grapheme.len())
    }
}

#[cfg(test)]
mod tests {
    use super::{Preedit, TextEdit};
    use crate::{Key, KeyInput, Modifiers};

    fn press(edit: &mut TextEdit, key: Key) {
        edit.key(&KeyInput {
            key,
            text: None,
            modifiers: Modifiers::default(),
        });
    }

    fn shift(edit: &mut TextEdit, key: Key) {
        edit.key(&KeyInput {
            key,
            text: None,
            modifiers: Modifiers {
                shift: true,
                ..Modifiers::default()
            },
        });
    }

    #[test]
    fn cursor_moves_and_deletes_whole_graphemes() {
        let mut edit = TextEdit::default();
        // 「é」用组合字符写成两个码点，「👍🏽」是两个码点的表情。
        edit.insert("ae\u{301}👍🏽中");
        press(&mut edit, Key::Left);
        press(&mut edit, Key::Left);
        press(&mut edit, Key::Backspace);
        assert_eq!(edit.text(), "a👍🏽中");
        press(&mut edit, Key::Delete);
        assert_eq!(edit.text(), "a中");
    }

    #[test]
    fn preedit_shows_at_the_cursor_without_changing_text() {
        let mut edit = TextEdit::default();
        edit.insert("文件");
        press(&mut edit, Key::Left);
        edit.set_preedit(Some(Preedit {
            text: "guan".into(),
            cursor: Some((2, 2)),
        }));
        let shown = edit.displayed();
        assert_eq!(shown.text, "文guan件");
        assert_eq!(shown.preedit, Some(3..7));
        assert_eq!(shown.cursor, 5);
        assert_eq!(edit.text(), "文件");
        // 输入法把整段拼写标出来时，光标在这段的末尾。
        edit.set_preedit(Some(Preedit {
            text: "wen jian".into(),
            cursor: Some((0, 8)),
        }));
        assert_eq!(edit.displayed().cursor, 3 + 8);
    }

    #[test]
    fn placing_the_cursor_never_splits_a_grapheme() {
        let mut edit = TextEdit::default();
        edit.insert("ae\u{301}b");
        // 字节 2 在「é」的组合符中间：落到「é」的开头。
        edit.place_cursor(2);
        edit.insert("x");
        assert_eq!(edit.text(), "axe\u{301}b");
        edit.set_text("新的");
        edit.place_cursor(100);
        edit.insert("!");
        assert_eq!(edit.text(), "新的!");
    }

    #[test]
    fn shift_selects_and_typing_replaces_the_selection() {
        let mut edit = TextEdit::default();
        edit.insert("文件夹名");
        shift(&mut edit, Key::Left);
        shift(&mut edit, Key::Left);
        assert_eq!(edit.selected_text(), "夹名");
        edit.insert("名称");
        assert_eq!(edit.text(), "文件名称");
        edit.select_all();
        press(&mut edit, Key::Left);
        assert_eq!(
            (edit.cursor(), edit.selection()),
            (0, None),
            "不按 Shift 往左：落到选中那段的开头"
        );
        edit.select(3..6);
        press(&mut edit, Key::Backspace);
        assert_eq!(edit.text(), "文名称");
        edit.select(0..3);
        edit.set_preedit(Some(Preedit {
            text: "wen".into(),
            cursor: None,
        }));
        assert_eq!(edit.text(), "名称", "开始拼字时选中的被换掉");
    }

    #[test]
    fn delete_surrounding_never_splits_a_character() {
        let mut edit = TextEdit::default();
        edit.insert("中文");
        // 光标前 4 字节落在「中」的中间：收到「中」的开头。
        edit.delete_surrounding(4, 0);
        assert_eq!(edit.text(), "");
    }
}
