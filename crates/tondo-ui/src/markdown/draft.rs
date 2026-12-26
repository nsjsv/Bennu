//! 编辑器里的那篇 Markdown（[`Draft`]）：原文、光标、撤销（[`tondo::TextEdit`]）和解析好的样子（[`Document`]）放在
//! 一起，应用和编辑器共用一份（改的时候不拷整篇）。每改一次原文，只重新解析改到的那一小段。

use std::cell::{Ref, RefCell, RefMut};
use std::ops::Range;
use std::rc::Rc;

use tondo::{TextChange, TextEdit};

use super::document::{Document, Splice};
use super::ReadingPlace;

/// 一篇正在编辑的 Markdown。应用留着它（存盘时取 [`Draft::text`]），描述编辑器时交给 [`super::markdown_editor`]；
/// 编辑器就地改它，改了以后让应用知道（[`super::MarkdownEditor::on_edit`]）。拷一份 `Draft` 是同一篇。
#[derive(Clone)]
pub struct Draft(Rc<RefCell<DraftState>>);

pub(crate) struct DraftState {
    pub(crate) edit: TextEdit,
    pub(crate) document: Document,
    /// 改过几次（打字、删、撤销都算）：应用比它知道存过以后改没改。
    revision: u64,
    /// 应用整篇换过几次（[`Draft::rewrite`]）：编辑器比它知道要从头排。
    rewrites: u64,
    /// 应用选中过几次（[`Draft::select`]）：编辑器比它知道要滚过去。
    jumps: u64,
    /// 应用要编辑器拿键盘几次（[`Draft::take_keyboard`]）。
    keyboard_asks: u64,
}

/// 解析好的一篇原文：长的在后台解析，拿到界面线程上直接用。
#[derive(Debug)]
pub struct ParsedSource {
    source: String,
    document: Document,
}

impl ParsedSource {
    pub fn new(source: impl Into<String>) -> Self {
        let source = source.into();
        let document = Document::parse(&source);
        Self { source, document }
    }

    pub fn source(&self) -> &str {
        &self.source
    }
}

impl Draft {
    pub fn new(source: impl Into<String>) -> Self {
        Self::of(ParsedSource::new(source))
    }

    pub fn of(parsed: ParsedSource) -> Self {
        let mut edit = TextEdit::default();
        edit.set_text(parsed.source);
        edit.take_change();
        edit.place_cursor(0);
        Self(Rc::new(RefCell::new(DraftState {
            edit,
            document: parsed.document,
            revision: 0,
            rewrites: 0,
            jumps: 0,
            keyboard_asks: 0,
        })))
    }

    /// 光标先放在 `place` 记着的那一块的开头：接着看的地方改，不从头找。那里是一段 HTML 时放在它后面：一进来就把看着的
    /// 换成了标签，人不知道点了什么。
    pub fn starting_at(self, place: &ReadingPlace) -> Self {
        {
            let mut state = self.0.borrow_mut();
            let blocks = state.document.blocks().len();
            if let Some(last) = blocks.checked_sub(1) {
                let first = place.block().min(last);
                let written_plainly = |block: &usize| state.document.html(*block).is_none();
                let block = (first..blocks).find(written_plainly).unwrap_or(first);
                let at = state.document.lines(block).start;
                state.edit.place_cursor(at);
            }
        }
        self
    }

    /// 换成 `parsed`（盘上的文件被别处改了，重新读的）。算一步改动，撤销回得去；光标、看着的地方尽量不动。
    pub fn rewrite(&self, parsed: ParsedSource) {
        let mut state = self.0.borrow_mut();
        let (caret, len) = (state.edit.cursor(), state.edit.text().len());
        state.edit.replace(0..len, &parsed.source);
        state.edit.place_cursor(caret);
        // 这一次改动不用再解析：整篇是解析好的。
        state.edit.take_change();
        state.document = parsed.document;
        state.revision += 1;
        state.rewrites += 1;
    }

    /// 现在的原文（存盘用）。
    pub fn text(&self) -> String {
        self.0.borrow().edit.text().to_owned()
    }

    /// 看一眼现在的原文，不抄一份。
    pub fn with_source<T>(&self, look: impl FnOnce(&str) -> T) -> T {
        look(self.0.borrow().edit.text())
    }

    /// 选中的是原文的哪一段；没选中的是光标那里，空的。
    pub fn selection(&self) -> Range<usize> {
        let state = self.0.borrow();
        let caret = state.edit.cursor();
        state.edit.selection().unwrap_or(caret..caret)
    }

    /// 选中原文的 `range`，编辑器滚到看得见它（查找跳到一处）。
    pub fn select(&self, range: Range<usize>) {
        let mut state = self.0.borrow_mut();
        state.edit.select(range);
        state.jumps += 1;
    }

    /// 键盘给这篇的编辑器（查找条关了，接着改）。
    pub fn take_keyboard(&self) {
        self.0.borrow_mut().keyboard_asks += 1;
    }

    /// 改过几次：存的时候记下，之后不一样就是没存。
    pub fn revision(&self) -> u64 {
        self.0.borrow().revision
    }

    pub(crate) fn same(&self, other: &Draft) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }

    pub(crate) fn state(&self) -> Ref<'_, DraftState> {
        self.0.borrow()
    }

    pub(crate) fn state_mut(&self) -> RefMut<'_, DraftState> {
        self.0.borrow_mut()
    }
}

impl DraftState {
    /// 原文刚改过（[`TextEdit`] 上的一次操作以后调）：重新解析改到的那一小段，返回原文改了哪一截、哪几块换了；没改
    /// 就是 `None`。
    pub(crate) fn sync(&mut self) -> Option<(TextChange, Splice)> {
        let change = self.edit.take_change()?;
        self.revision += 1;
        let splice = self
            .document
            .edit(self.edit.text(), change.replaced(), change.inserted);
        Some((change, splice))
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    pub(crate) fn rewrites(&self) -> u64 {
        self.rewrites
    }

    pub(crate) fn jumps(&self) -> u64 {
        self.jumps
    }

    pub(crate) fn keyboard_asks(&self) -> u64 {
        self.keyboard_asks
    }
}
