use std::ops::Range;

use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

use crate::{ImeInput, Key, KeyInput};

/// 输入法正在拼、还没上屏的文字。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Preedit {
    pub text: String,
    /// 输入法标出的范围（字节）：两端相等是光标，不等是高亮的一段（拼音输入法常把整段拼写
    /// 标出来）。光标画在范围的末端；输入法不给时画在拼写末尾。
    pub cursor: Option<(usize, usize)>,
}

/// 输入框（单行、多行）、编辑器里的文字、光标和选中的一段。光标按字素（用户眼里的一个字）移动和删除，
/// 不会把一个带声调的字母、一个表情拆成两半；按住 Ctrl 按词挪、按词删。能撤销、重做。
///
/// 每次按键只看光标附近、只记改了的那一截：几兆的文章里打字和几个字的输入框一样快。
#[derive(Clone, Debug, Default)]
pub struct TextEdit {
    text: String,
    /// 字节位置，总落在字素边界上。
    cursor: usize,
    /// 选中那一段的另一头（拖、按住 Shift 挪时不动的那头）；和光标一样时就是没选中。
    anchor: Option<usize>,
    preedit: Option<Preedit>,
    history: History,
    /// 上次取走以后字改了哪一截（几次改动并成一截），见 [`TextEdit::take_change`]。
    change: Option<TextChange>,
}

/// 字改了哪一截：原来从 `start` 起 `removed` 个字节换成了 `inserted` 个字节。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextChange {
    pub start: usize,
    pub removed: usize,
    pub inserted: usize,
}

impl TextChange {
    /// 原来的那一段。
    pub fn replaced(&self) -> Range<usize> {
        self.start..self.start + self.removed
    }

    /// 先改了 `self`、接着又改了 `next`（按改完 `self` 以后的位置说的）：并成对原来的字的一次改动。
    fn then(self, next: TextChange) -> TextChange {
        let shown_end = self.start + self.inserted;
        // 改完 `self` 以后的位置换回原来的位置：落在 `self` 新放进去的那截里的算到那截的两头。
        let back = |at: usize, toward_end: bool| match at {
            at if at < self.start => at,
            at if at >= shown_end => at - self.inserted + self.removed,
            _ if toward_end => self.start + self.removed,
            _ => self.start,
        };
        let start = self.start.min(back(next.start, false));
        let end = (self.start + self.removed).max(back(next.start + next.removed, true));
        let growth =
            (self.inserted + next.inserted) as isize - (self.removed + next.removed) as isize;
        TextChange {
            start,
            removed: end - start,
            inserted: ((end - start) as isize + growth) as usize,
        }
    }
}

/// 撤销、重做：每一步记下改了哪一截、原来是什么。连着打的一个词、连着按的删除并成一步（打一句话撤销时一个词一个词
/// 退，不是一个字一个字退）。
#[derive(Clone, Debug, Default)]
struct History {
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// 上一次改的是哪一种、改完光标在哪：接着同一种、光标没挪过才并进上一步。
    last: Option<(Edit, usize)>,
}

/// 记得的步数：再多的最早的丢掉。
const HISTORY_STEPS: usize = 100;

/// 一步改动：原来从 `at` 起的 `removed` 换成了 `inserted`，前后光标、选中的另一头在哪。
#[derive(Clone, Debug)]
struct Step {
    at: usize,
    removed: String,
    inserted: String,
    before: (usize, Option<usize>),
    after: (usize, Option<usize>),
}

impl Step {
    /// 接着上一步打字、删字的一步并进来：打的字接在后面，退格删的在前面，Delete 删的在后面。并不上的（不挨着）
    /// 返回假。
    fn absorb(&mut self, next: &Step) -> bool {
        let typed_on = next.removed.is_empty() && next.at == self.at + self.inserted.len();
        let erasing = next.inserted.is_empty() && self.inserted.is_empty();
        if typed_on {
            self.inserted.push_str(&next.inserted);
        } else if erasing && next.at + next.removed.len() == self.at {
            self.at = next.at;
            self.removed.insert_str(0, &next.removed);
        } else if erasing && next.at == self.at {
            self.removed.push_str(&next.removed);
        } else {
            return false;
        }
        self.after = next.after;
        true
    }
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
        let removed = self.text.len();
        self.text = text.into();
        self.note(TextChange {
            start: 0,
            removed,
            inserted: self.text.len(),
        });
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

    /// 落到不晚于 `byte` 的字素边界上（只看附近的几个字）。
    fn snap(&self, byte: usize) -> usize {
        let mut byte = byte.min(self.text.len());
        while !self.text.is_char_boundary(byte) {
            byte -= 1;
        }
        let mut cursor = GraphemeCursor::new(byte, self.text.len(), true);
        match cursor.is_boundary(&self.text, 0) {
            Ok(true) => byte,
            _ => cursor
                .prev_boundary(&self.text, 0)
                .ok()
                .flatten()
                .unwrap_or(0),
        }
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
                    self.type_over_selection(typed);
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
    fn erase(&mut self, around: impl FnOnce(&Self) -> Option<Range<usize>>) -> bool {
        if let Some(range) = self.selection().or_else(|| around(self)) {
            self.splice(Edit::Deleting, range, "");
        }
        self.anchor = None;
        true
    }

    /// 把 `range` 换成 `inserted`，光标放到新放进去的那截后面，不选中；给撤销记下这一步：和上一步同一种、光标还在
    /// 上一步改完的地方就并进上一步。打字时打了空格、换行另起一步：撤销一个词一个词退。
    fn splice(&mut self, kind: Edit, range: Range<usize>, inserted: &str) {
        if range.is_empty() && inserted.is_empty() {
            return;
        }
        let word_break =
            kind == Edit::Typing && self.text[..self.cursor].ends_with(char::is_whitespace);
        let continues =
            kind != Edit::Other && !word_break && self.history.last == Some((kind, self.cursor));
        let before = (self.cursor, self.anchor);
        let removed = self.text[range.clone()].to_owned();
        self.text.replace_range(range.clone(), inserted);
        self.cursor = range.start + inserted.len();
        self.anchor = None;
        let after = (self.cursor, None);
        let step = Step {
            at: range.start,
            removed,
            inserted: inserted.to_owned(),
            before,
            after,
        };
        let merged = continues
            && self
                .history
                .undo
                .last_mut()
                .is_some_and(|last| last.absorb(&step));
        if !merged {
            self.history.undo.push(step);
            if self.history.undo.len() > HISTORY_STEPS {
                self.history.undo.remove(0);
            }
        }
        self.history.redo.clear();
        self.history.last = Some((kind, self.cursor));
        self.note(TextChange {
            start: range.start,
            removed: range.len(),
            inserted: inserted.len(),
        });
    }

    /// 记下字改了哪一截，和还没取走的并成一截。
    fn note(&mut self, change: TextChange) {
        self.change = Some(match self.change.take() {
            Some(earlier) => earlier.then(change),
            None => change,
        });
    }

    /// 上次取走以后字改了哪一截（打字、删、粘贴、撤销、输入法上屏都算）；没改过是 `None`。编辑器按它只重新解析、
    /// 重新排改到的那一小段。
    pub fn take_change(&mut self) -> Option<TextChange> {
        self.change.take()
    }

    /// 撤销上一步。返回用掉没有（没得撤的也算用掉：Ctrl+Z 不往外交）。
    fn undo(&mut self) -> bool {
        if let Some(step) = self.history.undo.pop() {
            let range = step.at..step.at + step.inserted.len();
            self.text.replace_range(range.clone(), &step.removed);
            self.note(TextChange {
                start: step.at,
                removed: range.len(),
                inserted: step.removed.len(),
            });
            (self.cursor, self.anchor) = step.before;
            self.history.redo.push(step);
            self.after_history();
        }
        true
    }

    fn redo(&mut self) -> bool {
        if let Some(step) = self.history.redo.pop() {
            let range = step.at..step.at + step.removed.len();
            self.text.replace_range(range.clone(), &step.inserted);
            self.note(TextChange {
                start: step.at,
                removed: range.len(),
                inserted: step.inserted.len(),
            });
            (self.cursor, self.anchor) = step.after;
            self.history.undo.push(step);
            self.after_history();
        }
        true
    }

    fn after_history(&mut self) {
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
        let range = self.selection().unwrap_or(self.cursor..self.cursor);
        self.splice(Edit::Other, range, inserted);
    }

    /// 把 `range` 换成 `inserted`，自成一步撤销，光标落在新放进去的那截后面（编辑器的回车接列表、加粗这些）。
    pub fn replace(&mut self, range: Range<usize>, inserted: &str) {
        let range = self.snap(range.start)..self.snap(range.end);
        self.splice(Edit::Other, range, inserted);
    }

    fn type_over_selection(&mut self, typed: &str) {
        let range = self.selection().unwrap_or(self.cursor..self.cursor);
        self.splice(Edit::Typing, range, typed);
    }

    /// 开始拼字时选中的那段先删掉：拼出来的字换掉它。
    pub fn set_preedit(&mut self, preedit: Option<Preedit>) {
        let preedit = preedit.filter(|preedit| !preedit.text.is_empty());
        if let Some(range) = self.selection().filter(|_| preedit.is_some()) {
            self.splice(Edit::Other, range, "");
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
        self.splice(Edit::Other, start..end, "");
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
        GraphemeCursor::new(self.cursor, self.text.len(), true)
            .prev_boundary(&self.text, 0)
            .ok()
            .flatten()
    }

    fn next_boundary(&self) -> Option<usize> {
        GraphemeCursor::new(self.cursor, self.text.len(), true)
            .next_boundary(&self.text, 0)
            .ok()
            .flatten()
    }

    /// 光标前面那个词的开头（跳过中间的空格、标点）；前面没有词是 0。词按 Unicode 的分词规则：汉字一个字一个词。
    /// 词不跨行：从光标所在的那一行往前一行行找，不从全文开头数起。
    fn previous_word_start(&self) -> usize {
        let mut start = self.cursor;
        loop {
            // 上一行的行首：光标正在行首时跳过前面那个换行符。
            let upto = match self.text[..start].ends_with('\n') {
                true => start - 1,
                false => start,
            };
            start = self.text[..upto]
                .rfind('\n')
                .map_or(0, |newline| newline + 1);
            let found = self.text[start..self.cursor]
                .unicode_word_indices()
                .map(|(at, _)| start + at)
                .next_back();
            match (found, start) {
                (Some(found), _) => return found,
                (None, 0) => return 0,
                (None, _) => {}
            }
        }
    }

    /// 光标后面那个词的末尾；后面没有词是全文末尾。一行行往后找。
    fn next_word_end(&self) -> usize {
        let mut end = self.cursor;
        loop {
            // 下一行的行尾：光标正在换行符上时跳过它。
            let from = match self.text[end..].starts_with('\n') {
                true => end + 1,
                false => end,
            };
            end = self.text[from..]
                .find('\n')
                .map_or(self.text.len(), |newline| from + newline);
            let found = self.text[self.cursor..end]
                .unicode_word_indices()
                .map(|(at, word)| self.cursor + at + word.len())
                .next();
            match (found, end == self.text.len()) {
                (Some(found), _) => return found,
                (None, true) => return self.text.len(),
                (None, false) => {}
            }
        }
    }
}

#[cfg(test)]
#[path = "text_edit_tests.rs"]
mod tests;
