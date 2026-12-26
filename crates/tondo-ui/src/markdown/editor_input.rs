//! 编辑器收到的事件：打字、删、撤销（[`tondo::TextEdit`]）；回车、Ctrl+B、Ctrl+I（`editor_rules.rs`）；上下键、翻页、
//! Home、End 按排好的样子挪；块和块之间的空隙一下跳过、退格一下删掉；输入法；剪切、复制、粘贴（复制的是原文）。
//! 按着指针做的（点、拖着选、拖着挪字、拖进来的）见 `editor_drag.rs`。

use tondo::{Key, KeyInput, PointerButton, Transfer, TransferKinds};

use super::document::Block;
use super::editor::{caret_spot, places, MarkdownEditor};
use super::editor_rules::{enter, toggle, Rewrite, Within};
use super::insets::point;
use super::segments::{find, Found, Segment};
use crate::widget::{Change, Event, EventCx, Status};
use crate::widgets::edit_menu::EditCommand;
use crate::widgets::text_input::clipboard_key;

impl<S: 'static> MarkdownEditor<S> {
    pub(super) fn handle(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        if self.menu.open_on(event, cx) {
            cx.request_focus();
            return Status::Handled;
        }
        if self.menu.close_on(event, cx) {
            return Status::Handled;
        }
        if let (Some(laid), false) = (&self.laid, self.holding()) {
            let [top, .., left] = self.margins_in(cx.scale());
            let under = |x, y| (laid.sheet).picture_waiting_at(x - left as f32, y - top as f32);
            if point(event, cx, &mut self.motion, &self.pictures, under) {
                return Status::Handled;
            }
        }
        if let Some(command) = EditCommand::of(event) {
            self.command(command, cx);
            return Status::Handled;
        }
        match event {
            Event::PointerPressed {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                self.press(cx, *x, *y);
                Status::Handled
            }
            Event::PointerMoved { x, y } if self.holding() => {
                self.pointer_moved(cx, *x, *y);
                Status::Handled
            }
            Event::PointerReleased { .. } if self.holding() => {
                self.release(cx);
                Status::Handled
            }
            // 中键粘贴主选区：先把光标放到点的地方（正在拼字时不挪）。
            Event::PointerPressed {
                x,
                y,
                button: PointerButton::Middle,
            } => {
                cx.request_focus();
                if let (Some(at), false) = (self.hit(cx.bounds(), *x, *y), self.composing()) {
                    self.draft.state_mut().edit.place_cursor(at);
                    self.changed(cx);
                }
                cx.paste_primary(TransferKinds::TEXT_AND_FILES);
                Status::Handled
            }
            Event::Key(input) if input.key == Key::Escape && !self.keeps_focus => {
                cx.release_focus();
                Status::Handled
            }
            Event::PressedElsewhere => {
                if !self.keeps_focus {
                    cx.release_focus();
                }
                Status::Handled
            }
            Event::Key(input) if clipboard_key(input).is_some() => {
                let command = match clipboard_key(input) {
                    Some('x') => EditCommand::Cut,
                    Some('c') => EditCommand::Copy,
                    _ => EditCommand::Paste,
                };
                self.command(command, cx);
                Status::Handled
            }
            Event::Key(input) => self.key(input, cx),
            Event::Ime(input) => {
                self.draft.state_mut().edit.ime(input.clone());
                self.changed(cx);
                cx.reveal_caret();
                Status::Handled
            }
            Event::Pasted(transfer) => {
                self.insert(transfer);
                self.changed(cx);
                cx.reveal_caret();
                Status::Handled
            }
            Event::DragOver { x, y, offered, .. }
                if TransferKinds::TEXT_AND_FILES.any_of(*offered) =>
            {
                cx.accept_drop(TransferKinds::TEXT_AND_FILES);
                self.aim_drop(cx, Some((*x, *y)));
                Status::Handled
            }
            Event::DragLeft => {
                self.aim_drop(cx, None);
                Status::Handled
            }
            Event::Drop { x, y, transfer, .. } => {
                // 没收成的没有东西可插。
                if let Some(text) = transfer.as_ref().ok().and_then(transferred) {
                    self.dropped(cx, *x, *y, text);
                }
                Status::Handled
            }
            Event::Focused(focused) => {
                self.has_focus = *focused;
                self.motion
                    .show_caret(*focused && cx.window_state().active, cx.caret_blink());
                self.aim();
                cx.invalidate(Change::PAINT | Change::ANIMATE);
                Status::Ignored
            }
            Event::WindowActive(active) => {
                self.motion.show_caret(*active, cx.caret_blink());
                cx.invalidate(Change::ANIMATE);
                Status::Ignored
            }
            Event::Wake => {
                // 自动滚和光标呼吸共用这一个定时：滚着的时候每帧来，顺便推呼吸。
                let scrolling = self.edge_scroll(cx);
                if self.has_focus && !scrolling {
                    self.motion.breathe();
                }
                cx.invalidate(Change::ANIMATE);
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }

    /// 原文、光标、选中变了以后：重新分段、重排改到的，改了原文交给应用，重画。
    pub(super) fn changed(&mut self, cx: &mut EventCx<'_, S>) {
        let (edited, relaid) = self.refresh(cx.text());
        if self.scrolled_at.is_none() {
            self.motion.wake_caret(cx.caret_blink());
        }
        if relaid {
            cx.invalidate(Change::LAYOUT);
        }
        cx.invalidate(Change::PAINT | Change::ANIMATE);
        if let (true, Some(action)) = (edited, self.on_edit.clone()) {
            cx.update(|app| action(app));
        }
    }

    pub(super) fn composing(&self) -> bool {
        self.draft.state().edit.preedit().is_some()
    }

    fn key(&mut self, input: &KeyInput, cx: &mut EventCx<'_, S>) -> Status {
        if !matches!(input.key, Key::Up | Key::Down | Key::PageUp | Key::PageDown) {
            self.column = None;
        }
        let used = self.rule_key(input, cx)
            || self.line_key(input, cx)
            || self.gap_key(input)
            || self.text_key(input);
        if !used {
            return Status::Ignored;
        }
        // Shift 加方向键选的，每按一下选好一次。
        if input.modifiers.shift {
            cx.select_primary(&self.selected_text());
        }
        self.changed(cx);
        cx.reveal_caret();
        Status::Handled
    }

    /// 回车、Shift+回车（就是换行）、Ctrl+B、Ctrl+I。
    fn rule_key(&mut self, input: &KeyInput, cx: &mut EventCx<'_, S>) -> bool {
        let modifiers = input.modifiers;
        let letter = input.text.as_deref().map(str::to_ascii_lowercase);
        let rewrite = match (input.key, modifiers.ctrl, letter.as_deref()) {
            (Key::Enter, false, _) if !modifiers.alt && modifiers.shift => {
                self.draft.state_mut().edit.insert("\n");
                return true;
            }
            (Key::Enter, false, _) if !modifiers.alt => {
                // 先删掉选中的，回车照删完的样子分。
                if self.has_selection() {
                    self.draft.state_mut().edit.insert("");
                    self.refresh(cx.text());
                }
                self.enter_rewrite()
            }
            (_, true, Some("b")) => self.toggle_rewrite("**"),
            (_, true, Some("i")) => self.toggle_rewrite("*"),
            _ => return false,
        };
        let mut state = self.draft.state_mut();
        let Rewrite {
            range,
            text,
            select,
        } = rewrite;
        state.edit.replace(range, &text);
        state.edit.select_between(select.start, select.end);
        true
    }

    fn enter_rewrite(&self) -> Rewrite {
        let state = self.draft.state();
        let (document, caret) = (&state.document, state.edit.cursor());
        let (within, end) = match find(document, &self.segments, caret) {
            Found::In(index) => {
                let within = match &self.segments[index] {
                    Segment::Block(block) => match &document.blocks()[*block] {
                        Block::Code { .. } => Within::Code,
                        Block::Table { .. } => Within::Table,
                        _ => Within::Text,
                    },
                    Segment::Line(_) => Within::Text,
                    Segment::Html { .. } => Within::Code,
                };
                (within, self.segments[index].range(document).end)
            }
            Found::Between(..) => (Within::Text, caret),
        };
        enter(state.edit.text(), caret, within, end)
    }

    fn toggle_rewrite(&self, mark: &str) -> Rewrite {
        let state = self.draft.state();
        let caret = state.edit.cursor();
        let selection = state.edit.selection().unwrap_or(caret..caret);
        toggle(state.edit.text(), selection, mark)
    }

    /// 上下键、翻页、Home、End：按排好的样子挪（按着 Ctrl 的 Home、End 到整篇头尾，交给 [`tondo::TextEdit`]）。
    fn line_key(&mut self, input: &KeyInput, cx: &mut EventCx<'_, S>) -> bool {
        let (key, modifiers) = (input.key, input.modifiers);
        let vertical = matches!(key, Key::Up | Key::Down | Key::PageUp | Key::PageDown);
        let edge = matches!(key, Key::Home | Key::End) && !modifiers.ctrl;
        if !(vertical || edge) || modifiers.alt {
            return false;
        }
        let page = cx.visible().height as f32;
        if vertical {
            // 要挪到的那一排先排好。
            let laid = self.unfold_with(|laid, script, caret| {
                laid.unfold_around(caret, page, cx.text(), script)
            });
            if laid == Some(true) {
                cx.invalidate(Change::LAYOUT);
            }
        }
        let Some(laid) = &self.laid else {
            return false;
        };
        let target = {
            let state = self.draft.state();
            let places = places(&self.segments, self.shown, &state, laid);
            let spot = caret_spot(&places, &state);
            let (x, top, _) = laid.sheet.caret(spot);
            let column = match vertical {
                true => *self.column.get_or_insert(x),
                false => x,
            };
            let down = matches!(key, Key::Down | Key::PageDown | Key::End);
            let reached = match key {
                Key::Up | Key::Down => laid.sheet.vertical(spot, down, column),
                Key::PageUp | Key::PageDown => {
                    let y = if down { top + page } else { top - page };
                    Some(laid.sheet.hit(column, y.clamp(0.0, laid.sheet.height())))
                }
                _ => Some(laid.sheet.row_edge(spot, down)),
            };
            let target = match reached {
                Some(spot) => places.source(spot),
                None if down => state.edit.text().len(),
                None => 0,
            };
            places.snap(target, down)
        };
        let mut state = self.draft.state_mut();
        match modifiers.shift {
            true => state.edit.extend_to(target),
            false => state.edit.place_cursor(target),
        }
        true
    }

    /// 退格在一段的开头、Delete 在一段的末尾，和旁边那段隔着空行：一下删掉中间的空隙，两段并成一段（空段落整个
    /// 删掉）。
    fn gap_key(&mut self, input: &KeyInput) -> bool {
        let backward = match input.key {
            Key::Backspace => true,
            Key::Delete => false,
            _ => return false,
        };
        let Some(laid) = &self.laid else {
            return false;
        };
        let gap = {
            let state = self.draft.state();
            if state.edit.selection().is_some() || state.edit.preedit().is_some() {
                return false;
            }
            let places = places(&self.segments, self.shown, &state, laid);
            let caret = state.edit.cursor();
            match backward {
                true => places.gap_before(caret),
                false => places.gap_after(caret),
            }
        };
        let Some(gap) = gap else {
            return false;
        };
        self.draft.state_mut().edit.replace(gap, "");
        true
    }

    /// 交给 [`tondo::TextEdit`] 的：打字、删、左右挪、按词挪删、撤销。左右挪进了块和块之间的空隙，照挪的方向跳到下一段
    /// 的开头、上一段的末尾。
    fn text_key(&mut self, input: &KeyInput) -> bool {
        let before = self.draft.state().edit.cursor();
        if !self.draft.state_mut().edit.key(input) {
            return false;
        }
        let Some(laid) = self
            .laid
            .as_ref()
            .filter(|_| matches!(input.key, Key::Left | Key::Right | Key::Home | Key::End))
        else {
            return true;
        };
        let (cursor, snapped) = {
            let state = self.draft.state();
            let cursor = state.edit.cursor();
            let places = places(&self.segments, self.shown, &state, laid);
            (cursor, places.snap(cursor, cursor > before))
        };
        if snapped != cursor {
            let mut state = self.draft.state_mut();
            match input.modifiers.shift {
                true => state.edit.extend_to(snapped),
                false => state.edit.place_cursor(snapped),
            }
        }
        true
    }

    fn command(&mut self, command: EditCommand, cx: &mut EventCx<'_, S>) {
        match command {
            EditCommand::Cut | EditCommand::Copy if self.has_selection() => {
                cx.copy(Transfer::Text(self.selected_text()));
                if command == EditCommand::Cut {
                    self.draft.state_mut().edit.insert("");
                    self.changed(cx);
                    cx.reveal_caret();
                }
            }
            EditCommand::Cut | EditCommand::Copy => {}
            EditCommand::Paste => cx.paste(TransferKinds::TEXT_AND_FILES),
            EditCommand::SelectAll => {
                self.draft.state_mut().edit.select_all();
                cx.select_primary(&self.selected_text());
                self.changed(cx);
            }
        }
    }

    /// 粘贴的插到光标处。
    fn insert(&mut self, transfer: &Transfer) {
        if let Some(text) = transferred(transfer) {
            self.draft.state_mut().edit.insert(&text);
        }
    }
}

/// 粘贴、拖进来的东西换成插进去的字：文件按路径一个一行，换行统一成 `\n`。
fn transferred(transfer: &Transfer) -> Option<String> {
    match transfer {
        Transfer::Text(text) => Some(text.replace("\r\n", "\n")),
        Transfer::Files(files) => Some(files.join("\n")),
        // 粘贴、接住时只要文字和文件，平台不会交别的过来。
        Transfer::OwnFiles(_)
        | Transfer::Links(_)
        | Transfer::Image { .. }
        | Transfer::Formats(_) => None,
    }
}
