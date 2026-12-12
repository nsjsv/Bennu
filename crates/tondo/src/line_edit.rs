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

/// 单行输入框里的文字和光标。光标按字素（用户眼里的一个字）移动和删除，
/// 不会把一个带声调的字母、一个表情拆成两半。
#[derive(Clone, Debug, Default)]
pub struct LineEdit {
    text: String,
    /// 字节位置，总落在字素边界上。
    cursor: usize,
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
}

impl LineEdit {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn preedit(&self) -> Option<&Preedit> {
        self.preedit.as_ref()
    }

    /// 整个换掉（应用改了输入框里的值）：光标放到末尾，正在拼的丢掉。
    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.cursor = self.text.len();
        self.preedit = None;
    }

    /// 光标放到 `byte` 那里（点在字中间时落到这个字的开头）。
    pub fn place_cursor(&mut self, byte: usize) {
        let byte = byte.min(self.text.len());
        self.cursor = self
            .text
            .grapheme_indices(true)
            .map(|(index, _)| index)
            .take_while(|index| *index <= byte)
            .last()
            .unwrap_or(0);
        if byte == self.text.len() {
            self.cursor = byte;
        }
    }

    /// 编辑键和打出的字。返回用掉没有：Tab、Esc、回车这些留给别人。
    pub fn key(&mut self, input: &KeyInput) -> bool {
        match input.key {
            Key::Backspace => self.backspace(),
            Key::Delete => self.delete(),
            Key::Left => self.move_left(),
            Key::Right => self.move_right(),
            Key::Home => self.move_home(),
            Key::End => self.move_end(),
            _ => match input
                .text
                .as_deref()
                .filter(|_| !input.modifiers.ctrl && !input.modifiers.alt)
            {
                Some(typed) => self.insert(typed),
                None => return false,
            },
        }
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

    pub fn insert(&mut self, inserted: &str) {
        self.text.insert_str(self.cursor, inserted);
        self.cursor += inserted.len();
    }

    pub fn backspace(&mut self) {
        if let Some(start) = self.previous_boundary() {
            self.text.replace_range(start..self.cursor, "");
            self.cursor = start;
        }
    }

    pub fn delete(&mut self) {
        if let Some(end) = self.next_boundary() {
            self.text.replace_range(self.cursor..end, "");
        }
    }

    pub fn move_left(&mut self) {
        if let Some(start) = self.previous_boundary() {
            self.cursor = start;
        }
    }

    pub fn move_right(&mut self) {
        if let Some(end) = self.next_boundary() {
            self.cursor = end;
        }
    }

    pub fn move_home(&mut self) {
        self.cursor = 0;
    }

    pub fn move_end(&mut self) {
        self.cursor = self.text.len();
    }

    pub fn set_preedit(&mut self, preedit: Option<Preedit>) {
        self.preedit = preedit.filter(|preedit| !preedit.text.is_empty());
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
    }

    pub fn displayed(&self) -> DisplayedText {
        let Some(preedit) = &self.preedit else {
            return DisplayedText {
                text: self.text.clone(),
                cursor: self.cursor,
                preedit: None,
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
    use super::{LineEdit, Preedit};

    #[test]
    fn cursor_moves_and_deletes_whole_graphemes() {
        let mut edit = LineEdit::default();
        // 「é」用组合字符写成两个码点，「👍🏽」是两个码点的表情。
        edit.insert("ae\u{301}👍🏽中");
        edit.move_left();
        edit.move_left();
        edit.backspace();
        assert_eq!(edit.text(), "a👍🏽中");
        edit.delete();
        assert_eq!(edit.text(), "a中");
    }

    #[test]
    fn preedit_shows_at_the_cursor_without_changing_text() {
        let mut edit = LineEdit::default();
        edit.insert("文件");
        edit.move_left();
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
        let mut edit = LineEdit::default();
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
    fn delete_surrounding_never_splits_a_character() {
        let mut edit = LineEdit::default();
        edit.insert("中文");
        // 光标前 4 字节落在「中」的中间：收到「中」的开头。
        edit.delete_surrounding(4, 0);
        assert_eq!(edit.text(), "");
    }
}
