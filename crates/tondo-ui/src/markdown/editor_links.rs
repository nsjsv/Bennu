//! 编辑器里的链接：指着、点了打开，`#标题` 跳过去；拖进来、粘贴的东西写成什么字。

use std::sync::Arc;

use tondo::{Rect, Transfer};

use super::document::Block;
use super::editor::{places, MarkdownEditor};
use super::editor_rules::Within;
use super::links::{inline_at, link_under};
use super::segments::{find, Found, Segment};
use super::sheet::{Pointed, Spot};
use crate::widget::{Change, EventCx};

impl<S: 'static> MarkdownEditor<S> {
    /// `(x, y)`（窗口坐标）那里点了就打开的链接通到哪，和它从哪到哪。光标在它里面、正在改它的不是；按着 Ctrl 都是。
    pub(super) fn link_under(
        &self,
        bounds: Rect,
        (x, y): (f64, f64),
        ctrl: bool,
    ) -> Option<(Arc<str>, [Spot; 2])> {
        self.on_link.as_ref()?;
        let laid = self.laid.as_ref()?;
        let page = self.page(bounds, laid.form.scale());
        let at = (x as f32 - page.x as f32, y as f32 - page.y as f32);
        let near = laid.sheet.hit(at.0, at.1);
        let block = laid.block(near.block)?;
        let state = self.draft.state();
        let (inline, _) = inline_at(&state.document.blocks()[block], &laid.sheet, near)?;
        let places = places(&self.segments, self.shown, &state, laid);
        let origin = state.document.lines(block).start;
        let (link, spots) = link_under(&laid.sheet, &inline.links, near, at, |link| {
            let (from, to) = (
                inline.source_at(link.shown.start),
                inline.source_end(link.shown.end),
            );
            [from, to].map(|at| places.spot(origin + at))
        })?;
        let caret = self.reveal_at.checked_sub(origin);
        let editing = caret.is_some_and(|caret| inline.edits_link(link, caret));
        (ctrl || !editing).then(|| (Arc::clone(&link.to), spots))
    }

    /// `(x, y)`（窗口坐标）那里能点的。
    pub(super) fn under(&self, bounds: Rect, at: (f64, f64), ctrl: bool) -> Option<Pointed> {
        let laid = self.laid.as_ref()?;
        let page = self.page(bounds, laid.form.scale());
        let within = (at.0 as f32 - page.x as f32, at.1 as f32 - page.y as f32);
        let picture = laid.sheet.picture_waiting_at(within.0, within.1);
        picture.or_else(|| {
            let (_, [from, to]) = self.link_under(bounds, at, ctrl)?;
            Some(Pointed::Link(from, to))
        })
    }

    /// 打开链接 `to`。通到这篇里标题的，光标放过去，那一段滚到最上面。
    pub(super) fn follow_link(&mut self, to: &str, cx: &mut EventCx<'_, S>) {
        let heading = {
            let document = &self.draft.state().document;
            let block = (to.strip_prefix('#')).and_then(|anchor| document.heading(anchor));
            block.map(|block| document.lines(block).start)
        };
        match (heading, self.on_link.clone()) {
            (Some(at), _) => {
                self.draft.state_mut().edit.place_cursor(at);
                self.changed(cx);
                self.destination = match find(&self.draft.state().document, &self.segments, at) {
                    Found::In(segment) => Some(segment),
                    Found::Between(..) => None,
                };
                cx.invalidate(Change::LAYOUT | Change::REVEAL);
            }
            (None, Some(open)) => cx.update(|app| open(app, to)),
            (None, None) => {}
        }
    }

    /// 原文 `at` 在什么里面，那一段到哪为止。
    pub(super) fn within(&self, at: usize) -> (Within, usize) {
        let state = self.draft.state();
        let document = &state.document;
        match find(document, &self.segments, at) {
            Found::In(index) => {
                let within = match &self.segments[index] {
                    Segment::Block(block) => match &document.blocks()[*block] {
                        Block::Code { .. } => Within::Code,
                        Block::Table { .. } => Within::Table,
                        Block::Text { .. } | Block::Rule => Within::Text,
                    },
                    Segment::Line(_) => Within::Text,
                    Segment::Html { .. } => Within::Code,
                };
                (within, self.segments[index].range(document).end)
            }
            Found::Between(..) => (Within::Text, at),
        }
    }

    /// 粘贴、拖到原文 `at` 处的东西换成插进去的字：换行统一成 `\n`；文件照应用说的写，代码里是地址，表格里不换行。
    pub(super) fn written(&self, transfer: &Transfer, at: usize) -> Option<String> {
        match transfer {
            Transfer::Text(text) => Some(text.replace("\r\n", "\n")),
            Transfer::Files(files) => Some(match (self.within(at).0, &self.write_files) {
                (Within::Code, _) | (_, None) => files.join("\n"),
                (Within::Table, Some(write)) => write(files).replace('\n', " "),
                (Within::Text, Some(write)) => write(files),
            }),
            // 粘贴、接住时只要文字和文件，平台不会交别的过来。
            Transfer::OwnFiles(_)
            | Transfer::Links(_)
            | Transfer::Image { .. }
            | Transfer::Formats(_) => None,
        }
    }
}
