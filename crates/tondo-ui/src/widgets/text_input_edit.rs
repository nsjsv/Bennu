//! 输入框里改了字以后的事：交给应用、重排；剪切复制粘贴全选；粘贴、拖进来的东西插进去；多行里按排出来的行挪。

use tondo::{DisplayedText, Key, KeyInput, Rect, Transfer, TransferKinds};

use super::{Lines, Shown, TextInput};
use crate::widget::{Change, EventCx};
use crate::widgets::edit_menu::EditCommand;

impl<S: 'static> TextInput<S> {
    /// 编辑完：字变了重排、交给应用；只挪了光标、改了选中就不用重排。
    /// 剪切、复制、粘贴（读到了交回来，见 [`Event::Pasted`]）、全选：快捷键和右键菜单都走这里。
    pub(super) fn edit_command(&mut self, command: EditCommand, cx: &mut EventCx<'_, S>) {
        match command {
            // 密码不往外交。
            EditCommand::Cut | EditCommand::Copy
                if self.edit.selection().is_some() && self.shown == Shown::Plain =>
            {
                cx.copy(Transfer::Text(self.edit.selected_text().to_owned()));
                if command == EditCommand::Cut {
                    self.edit.insert("");
                    self.edited(cx);
                    self.reveal_caret(cx);
                }
            }
            EditCommand::Cut | EditCommand::Copy => {}
            EditCommand::Paste => cx.paste(TransferKinds::TEXT_AND_FILES),
            EditCommand::SelectAll => {
                self.edit.select_all();
                self.offer_primary(cx);
                self.edited(cx);
            }
        }
    }

    pub(super) fn edited(&mut self, cx: &mut EventCx<'_, S>) {
        let shown = self.shown_text();
        // 字变了当场重排（字号、折行宽照上次排版的，换了的话排版时再排）：排好的字一直和框里的对得上，到下一帧
        // 之前输入法问光标在哪、指针按在哪个字上都答得上。原来留到排版，这之间答「没有光标」，平台当没有输入框、
        // 把输入法关了又开，输入法关的时候替按住的键补一个松开：长按删除只删一个字。还没排过的等排版。
        if let Some(shaped) = &mut self.shaped {
            if shaped.text.text() != shown.text {
                self.motion
                    .typed(shaped, self.lines, cx.text(), &shown.text);
                cx.invalidate(Change::LAYOUT);
            }
            self.retarget(shown);
            self.fit_rows();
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

    /// 粘贴、拖进来的东西插到光标处：文件按路径一个一行；值是一行的（单行、折着行的）换行换成空格，太长的截断。
    pub(super) fn insert_transfer(&mut self, transfer: &Transfer) {
        let text = match transfer {
            Transfer::Text(text) => text.clone(),
            Transfer::Files(files) => files.join("\n"),
            // 粘贴、接住时只要文字和文件，平台不会交别的过来。
            Transfer::OwnFiles(_)
            | Transfer::Links(_)
            | Transfer::Image { .. }
            | Transfer::Formats(_) => return,
        };
        let text = match self.lines {
            Lines::Single | Lines::Folded { .. } => {
                let letters = text.chars().take(LONGEST_LINE);
                letters
                    .map(|c| if matches!(c, '\r' | '\n') { ' ' } else { c })
                    .collect()
            }
            Lines::Multi { .. } => text,
        };
        self.edit.insert(&text);
    }

    /// 这一下 → 或 End 是不是要交给 [`TextInput::on_past_end`]：给了它、光标已经在最后、没选着字、没在拼字。
    pub(super) fn past_end(&self, input: &KeyInput) -> bool {
        self.on_past_end.is_some()
            && matches!(input.key, Key::Right | Key::End)
            && !input.modifiers.shift
            && self.edit.selection().is_none()
            && self.edit.preedit().is_none()
            && self.edit.cursor() == self.edit.text().len()
    }

    /// 折了行的上下键、翻页、Home、End：按排出来的行挪（按着 Ctrl 的 Home、End 到全文的头尾，不归这里）。返回用掉没有。
    pub(super) fn move_by_line(&mut self, input: &KeyInput) -> bool {
        let (Lines::Folded { .. } | Lines::Multi { .. }, Some(shaped), false) =
            (self.lines, &self.shaped, input.modifiers.ctrl)
        else {
            return false;
        };
        let (key, extend) = (input.key, input.modifiers.shift);
        let cursor = self.edit.cursor();
        let caret = shaped.text.caret(cursor);
        let middle = caret.top + caret.height / 2.0;
        let page = shaped.page_rows(self.lines);
        let down = match key {
            Key::Up => Some(-1),
            Key::Down => Some(1),
            Key::PageUp => Some(-page),
            Key::PageDown => Some(page),
            _ => None,
        };
        let target = match (down, key) {
            (Some(rows), _) => {
                let column = *self.column.get_or_insert(caret.x);
                shaped.text.vertical(cursor, rows, column)
            }
            (None, Key::Home) => shaped.text.hit(0.0, middle),
            (None, Key::End) => shaped.text.hit(f32::MAX, middle),
            (None, _) => return false,
        };
        if extend {
            self.edit.extend_to(target);
        } else {
            self.edit.place_cursor(target);
        }
        true
    }

    /// 画出来的样子：密码框每个字一个点，光标、选中、拼写的位置换成点里的。
    pub(super) fn shown_text(&self) -> DisplayedText {
        let shown = self.edit.displayed();
        if self.shown == Shown::Plain {
            return shown;
        }
        let at = |byte: usize| shown.text[..byte].chars().count() * MASK.len_utf8();
        DisplayedText {
            text: MASK.to_string().repeat(shown.text.chars().count()),
            cursor: at(shown.cursor),
            preedit: shown
                .preedit
                .as_ref()
                .map(|range| at(range.start)..at(range.end)),
            selection: shown
                .selection
                .as_ref()
                .map(|range| at(range.start)..at(range.end)),
        }
    }

    /// 字里第 `byte` 个字节在画出来的样子里是第几个字节。
    pub(super) fn to_shown(&self, byte: usize) -> usize {
        match self.shown {
            Shown::Plain => byte,
            Shown::Masked => self.edit.text()[..byte].chars().count() * MASK.len_utf8(),
        }
    }

    /// 选中画出来的样子里 `anchor`..`cursor` 那一段（按在点上、拖过的）：换成字里的位置再选。
    pub(super) fn select_shown(&mut self, anchor: usize, cursor: usize) {
        let to_text = |byte: usize| match self.shown {
            Shown::Plain => byte,
            Shown::Masked => {
                let text = self.edit.text();
                text.char_indices()
                    .nth(byte / MASK.len_utf8())
                    .map_or(text.len(), |(at, _)| at)
            }
        };
        let (anchor, cursor) = (to_text(anchor), to_text(cursor));
        self.edit.select_between(anchor, cursor);
    }

    /// 选好的字进主选区；密码不进。
    pub(super) fn offer_primary(&self, cx: &mut EventCx<'_, S>) {
        if self.shown == Shown::Plain {
            cx.select_primary(self.edit.selected_text());
        }
    }

    /// 值是一行的三击全选；密码框双击就全选（点画成一样的，没有词可选）。
    pub(super) fn selects_all(&self, clicks: u8) -> bool {
        match (self.lines, self.shown) {
            (Lines::Single | Lines::Folded { .. }, Shown::Plain) => clicks >= 3,
            (Lines::Single | Lines::Folded { .. }, Shown::Masked) => clicks >= 2,
            (Lines::Multi { .. }, _) => false,
        }
    }
}

/// 值是一行的框一次最多贴进多少个字：一行没法只排一部分，不小心把几兆的东西贴进地址栏、搜索框，之后每打一个字都要卡
/// 几秒。这么长排一遍几十毫秒。
const LONGEST_LINE: usize = 32_767;

/// 密码框里每个字画成的点。
const MASK: char = '•';

impl<S: 'static> TextInput<S> {
    /// 光标最后停的那一道竖线（物理像素）：输入法的候选框贴着它，不跟着光标滑。
    pub(super) fn caret(&self, bounds: Rect) -> Option<Rect> {
        let shaped = self.shaped.as_ref()?;
        let (x, y) = self.text_origin(bounds, shaped, self.motion.scroll_target());
        let caret = shaped.text.caret(shaped.cursor);
        let size = self.caret_box(shaped);
        Some(Rect::new(
            x + caret.x.round() as i32,
            y - self.scroll_left() + caret.top.round() as i32,
            size.width as i32,
            size.height as i32,
        ))
    }
}

/// Ctrl 加 C、X、V：复制、剪切、粘贴。
pub(crate) fn clipboard_key(input: &KeyInput) -> Option<char> {
    let typed = input.text.as_deref()?;
    let letter = typed
        .chars()
        .next()
        .filter(|_| typed.len() == 1)?
        .to_ascii_lowercase();
    (input.modifiers.ctrl && matches!(letter, 'c' | 'x' | 'v')).then_some(letter)
}
