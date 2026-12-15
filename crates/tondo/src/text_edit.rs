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
/// 不会把一个带声调的字母、一个表情拆成两半；按住 Ctrl 按词挪、按词删。能撤销、重做。
#[derive(Clone, Debug, Default)]
pub struct TextEdit {
    text: String,
    /// 字节位置，总落在字素边界上。
    cursor: usize,
    /// 选中那一段的另一头（拖、按住 Shift 挪时不动的那头）；和光标一样时就是没选中。
    anchor: Option<usize>,
    preedit: Option<Preedit>,
    history: History,
}

/// 撤销、重做：每一步记下改之前的样子。连着打的一个词、连着按的删除并成一步（打一句话撤销时一个词一个词退，
/// 不是一个字一个字退）。
#[derive(Clone, Debug, Default)]
struct History {
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// 上一次改的是哪一种、改完光标在哪：接着同一种、光标没挪过才并进上一步。
    last: Option<(Edit, usize)>,
}

/// 记得的步数：再多的最早的丢掉（多行的框每步记一份全文）。
const HISTORY_STEPS: usize = 100;

#[derive(Clone, Debug)]
struct Snapshot {
    text: String,
    cursor: usize,
    anchor: Option<usize>,
}

/// 一次改动是哪一种：打字、删字连着的能并成一步，别的（粘贴、剪切、输入法上屏）各自一步。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Edit {
    Typing,
    Deleting,
    Other,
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

    /// 整个换掉（应用改了输入框里的值）：光标放到末尾，正在拼的、选中的、撤销的历史都丢掉（撤销回去的是应用
    /// 不认的样子）。
    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.cursor = self.text.len();
        self.anchor = None;
        self.preedit = None;
        self.history = History::default();
    }

    /// 光标放到 `byte` 那里（点在字中间时落到这个字的开头），不选中。
    pub fn place_cursor(&mut self, byte: usize) {
        self.anchor = None;
        self.cursor = self.snap(byte);
        self.history.last = None;
    }

    /// 光标挪到 `byte`，原来的位置留作选中的另一头（拖着选、按住 Shift 挪）。
    pub fn extend_to(&mut self, byte: usize) {
        self.anchor = Some(self.anchor.unwrap_or(self.cursor));
        self.cursor = self.snap(byte);
        self.history.last = None;
    }

    /// 选中 `range`，光标在后头。
    pub fn select(&mut self, range: std::ops::Range<usize>) {
        self.select_between(range.start, range.end);
    }

    /// 选中 `anchor` 到 `cursor` 这一段，光标在 `cursor`（往前拖着选时光标在前头）。
    pub fn select_between(&mut self, anchor: usize, cursor: usize) {
        self.anchor = Some(self.snap(anchor));
        self.cursor = self.snap(cursor);
        self.history.last = None;
    }

    /// 选中那一段不动的那头；没选中是光标（按着 Shift 点时从它扩）。
    pub fn anchor(&self) -> usize {
        self.anchor.unwrap_or(self.cursor)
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

    /// 编辑键和打出的字。按住 Shift 挪光标是选；按住 Ctrl 左右按词挪、退格和 Delete 按词删；Ctrl+A 全选，
    /// Ctrl+Z 撤销，Ctrl+Shift+Z、Ctrl+Y 重做。返回用掉没有：Tab、Esc、回车这些留给别人。
    pub fn key(&mut self, input: &KeyInput) -> bool {
        let modifiers = input.modifiers;
        let by_word = modifiers.ctrl;
        let target = match input.key {
            Key::Backspace => {
                return self.erase(|edit| {
                    let start = match by_word {
                        true => edit.previous_word_start(),
                        false => edit.previous_boundary()?,
                    };
                    (start < edit.cursor).then_some(start..edit.cursor)
                })
            }
            Key::Delete => {
                return self.erase(|edit| {
                    let end = match by_word {
                        true => edit.next_word_end(),
                        false => edit.next_boundary()?,
                    };
                    (end > edit.cursor).then_some(edit.cursor..end)
                })
            }
            // 选中时不按 Shift 往左右挪：光标落到选中那段的这一头，不再多挪一个字。
            Key::Left => match self.selection().filter(|_| !modifiers.shift) {
                Some(range) => range.start,
                None if by_word => self.previous_word_start(),
                None => self.previous_boundary().unwrap_or(self.cursor),
            },
            Key::Right => match self.selection().filter(|_| !modifiers.shift) {
                Some(range) => range.end,
                None if by_word => self.next_word_end(),
                None => self.next_boundary().unwrap_or(self.cursor),
            },
            Key::Home => 0,
            Key::End => self.text.len(),
            _ if modifiers.ctrl => {
                return match input.text.as_deref().map(str::to_lowercase).as_deref() {
                    Some("a") => {
                        self.select_all();
                        true
                    }
                    Some("z") if modifiers.shift => self.redo(),
                    Some("z") => self.undo(),
                    Some("y") => self.redo(),
                    _ => false,
                };
            }
            _ => match input.text.as_deref().filter(|_| !modifiers.alt) {
                Some(typed) => {
                    self.change(Edit::Typing, |edit| edit.replace_selection(typed));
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

    /// 删掉选中的一段；没选中就删 `around` 给的那一段（光标前、后一个字或一个词）。
    fn erase(&mut self, around: impl FnOnce(&Self) -> Option<std::ops::Range<usize>>) -> bool {
        if let Some(range) = self.selection().or_else(|| around(self)) {
            self.change(Edit::Deleting, |edit| {
                edit.text.replace_range(range.clone(), "");
                edit.cursor = range.start;
                edit.anchor = None;
            });
        }
        self.anchor = None;
        true
    }

    /// 改一下文字，先给撤销记下改之前的样子：和上一步同一种、光标还在上一步改完的地方就并进上一步。打字时
    /// 打了空格、换行另起一步：撤销一个词一个词退。
    fn change(&mut self, kind: Edit, apply: impl FnOnce(&mut Self)) {
        let word_break =
            kind == Edit::Typing && self.text[..self.cursor].ends_with(char::is_whitespace);
        let continues =
            kind != Edit::Other && !word_break && self.history.last == Some((kind, self.cursor));
        // 并进上一步的不用另记一份全文：连着打字时每个字不多拷一遍。
        let before = (!continues).then(|| self.snapshot());
        apply(self);
        if let Some(before) = before {
            if before.text == self.text {
                return;
            }
            self.history.undo.push(before);
            if self.history.undo.len() > HISTORY_STEPS {
                self.history.undo.remove(0);
            }
        }
        self.history.redo.clear();
        self.history.last = Some((kind, self.cursor));
    }

    /// 撤销上一步。返回用掉没有（没得撤的也算用掉：Ctrl+Z 不往外交）。
    fn undo(&mut self) -> bool {
        if let Some(snapshot) = self.history.undo.pop() {
            let current = self.snapshot();
            self.history.redo.push(current);
            self.restore(snapshot);
        }
        true
    }

    fn redo(&mut self) -> bool {
        if let Some(snapshot) = self.history.redo.pop() {
            let current = self.snapshot();
            self.history.undo.push(current);
            self.restore(snapshot);
        }
        true
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            text: self.text.clone(),
            cursor: self.cursor,
            anchor: self.anchor,
        }
    }

    fn restore(&mut self, snapshot: Snapshot) {
        self.text = snapshot.text;
        self.cursor = snapshot.cursor;
        self.anchor = snapshot.anchor;
        self.preedit = None;
        self.history.last = None;
    }

    /// 输入法的一次更新。
    pub fn ime(&mut self, input: ImeInput) {
        match input {
            ImeInput::DeleteSurrounding { before, after } => self.delete_surrounding(before, after),
            ImeInput::Commit(text) => self.insert(&text),
            ImeInput::Preedit(preedit) => self.set_preedit(preedit),
        }
    }

    /// 在光标处插入（选中了一段就换掉它）：粘贴、拖进来、剪切（插入空的）、换行，各自一步撤销。
    pub fn insert(&mut self, inserted: &str) {
        self.change(Edit::Other, |edit| edit.replace_selection(inserted));
    }

    fn replace_selection(&mut self, inserted: &str) {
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
        if preedit.is_some() && self.selection().is_some() {
            self.change(Edit::Other, |edit| edit.replace_selection(""));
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
        self.change(Edit::Other, |edit| {
            edit.text.replace_range(start..end, "");
            edit.cursor = start;
            edit.anchor = None;
        });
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

    /// 光标前面那个词的开头（跳过中间的空格、标点）；前面没有词是 0。词按 Unicode 的分词规则：汉字一个字一个词。
    fn previous_word_start(&self) -> usize {
        self.text
            .unicode_word_indices()
            .map(|(start, _)| start)
            .take_while(|start| *start < self.cursor)
            .last()
            .unwrap_or(0)
    }

    /// 光标后面那个词的末尾；后面没有词是全文末尾。
    fn next_word_end(&self) -> usize {
        self.text
            .unicode_word_indices()
            .map(|(start, word)| start + word.len())
            .find(|end| *end > self.cursor)
            .unwrap_or(self.text.len())
    }
}

#[cfg(test)]
#[path = "text_edit_tests.rs"]
mod tests;
