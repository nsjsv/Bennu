//! 编辑器里的那篇 Markdown（[`Draft`]）：原文、光标、撤销（[`tondo::TextEdit`]）和解析好的样子（[`Document`]）放在
//! 一起，应用和编辑器共用一份（改的时候不拷整篇）。每改一次原文，只重新解析改到的那一小段。

use std::cell::{Ref, RefCell, RefMut};
use std::rc::Rc;

use tondo::{TextChange, TextEdit};

use super::document::{Document, Splice};

/// 一篇正在编辑的 Markdown。应用留着它（存盘时取 [`Draft::text`]），描述编辑器时交给 [`super::markdown_editor`]；
/// 编辑器就地改它，改了以后让应用知道（[`super::MarkdownEditor::on_edit`]）。拷一份 `Draft` 是同一篇。
#[derive(Clone)]
pub struct Draft(Rc<RefCell<DraftState>>);

pub(crate) struct DraftState {
    pub(crate) edit: TextEdit,
    pub(crate) document: Document,
    /// 改过几次（打字、删、撤销都算）：应用比它知道存过以后改没改。
    revision: u64,
}

impl Draft {
    pub fn new(source: impl Into<String>) -> Self {
        let mut edit = TextEdit::default();
        edit.set_text(source);
        edit.take_change();
        edit.place_cursor(0);
        let document = Document::parse(edit.text());
        Self(Rc::new(RefCell::new(DraftState {
            edit,
            document,
            revision: 0,
        })))
    }

    /// 现在的原文（存盘用）。
    pub fn text(&self) -> String {
        self.0.borrow().edit.text().to_owned()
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
}
