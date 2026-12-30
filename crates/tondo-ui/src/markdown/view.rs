//! 只读的 Markdown（[`super::markdown`]）：整篇排在一张纸上（[`Sheet`]），能跨块拖着选、双击选词、三击选一块、
//! Ctrl+A、复制，选好的进主选区；右键有复制、全选。点了才拿焦点，不在 Tab 的路上（和能选的段落一样）。

use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use tondo::accesskit::{Node, Role};
use tondo::{Color, Painter, PointerButton, PointerShape, Rect, TextSystem, Transfer};

use super::document::{Document, InlineLink};
use super::editor_motion::{Fate, Left, Motion, Moved};
use super::insets::{point, pointer_at};
use super::links::{inline_at, link_under};
use super::pictures::Pictures;
use super::sheet::{Form, Piece, Pointed, Shaper, Sheet, Spot, Stage, Still};
use super::{LinkAction, ReadingPlace};
use crate::runtime::REVEAL_MARGIN;
use crate::theme::Palette;
use crate::units::{fill, Constraints, Extent, Frame, Length};
use crate::widget::{
    newer, AccessCx, Animation, Change, Children, Event, EventCx, LayoutCx, PaintCx, Status, Widget,
};
use crate::widgets::edit_menu::{EditCommand, EditMenu, Editing};
use crate::widgets::press::Clicks;
use crate::widgets::selection_edges::SelectionEdges;

/// 要垫底色标出来的一处：第几个单元、单元文字里的字节范围。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    pub unit: usize,
    pub range: Range<usize>,
}

/// 一篇里标出来的几处（搜索的匹配）。
#[derive(Clone)]
pub struct Marks {
    /// 按单元号、起点排好。
    pub all: Arc<[Mark]>,
    /// 当前那一处是第几个：换了就滚到看得见。
    pub current: Option<usize>,
    /// 底色照主题和是不是当前那处给。
    pub tint: fn(&Palette, bool) -> Color,
}

pub struct MarkdownView<S> {
    document: Arc<Document>,
    marks: Option<Marks>,
    /// 字、缩进、代码块的边一起放大到几倍。
    zoom: f32,
    place: ReadingPlace,
    on_link: Option<LinkAction<S>>,
    /// 点了 `#标题` 要滚到最上面的那一块。
    destination: Option<usize>,
    pictures: Pictures,
    /// 排好的照着图第几次交回来的样子（[`Pictures::revision`]）。
    pictures_seen: u64,
    folds: Folds,
    /// 排好的整篇和排它时的排法：变了重排。
    sheet: Option<(Form, Sheet)>,
    /// 选中的两头：不动的那头、光标那头。
    selection: Option<(Spot, Spot)>,
    clicks: Clicks,
    stretch: Stretch,
    dragging: bool,
    has_focus: bool,
    /// 最近一次按在哪：刚选上时底色从这里往两边展开。
    pressed: Spot,
    menu: EditMenu,
    /// 选中底色两头的动作，和两头上一帧画在哪（变了才重画）。
    edges: SelectionEdges,
    painted: [i32; 2],
    /// 图到了、变高了，下面的让开；图淡入。
    motion: Motion,
}

impl<S: 'static> MarkdownView<S> {
    pub(super) fn new(document: Arc<Document>, marks: Option<Marks>) -> Self {
        let mut view = Self {
            folds: Folds::of(&document),
            document,
            marks,
            zoom: 1.0,
            place: ReadingPlace::default(),
            on_link: None,
            destination: None,
            pictures: Pictures::default(),
            pictures_seen: 0,
            sheet: None,
            selection: None,
            clicks: Clicks::default(),
            stretch: Stretch::default(),
            dragging: false,
            has_focus: false,
            pressed: Spot::default(),
            menu: EditMenu::default(),
            edges: SelectionEdges::default(),
            painted: [i32::MIN; 2],
            motion: Motion::new(),
        };
        view.reveal_mark();
        view
    }

    /// 当前那处匹配收在折叠里的话，展开它。
    fn reveal_mark(&mut self) {
        let block = (self.current_mark()).and_then(|mark| self.document.block_of_unit(mark.unit));
        if let Some(block) = block {
            self.folds.reveal(block);
        }
    }

    /// 文章里的图向它要。
    pub fn pictures(mut self, pictures: &Pictures) -> Self {
        self.pictures = pictures.clone();
        self
    }

    /// 要的图到了几张：里面有它们的块重排，图淡入，下面的让开；看着的上面有图到了，看着的不动。
    fn take_pictures(&mut self, text: &mut TextSystem) {
        let seen = std::mem::replace(&mut self.pictures_seen, self.pictures.revision());
        self.motion.picture_arrivals(&self.pictures, seen);
        let Some((_, sheet)) = &self.sheet else {
            return;
        };
        let changed: Vec<usize> = (sheet.pieces().enumerate())
            .filter(|(_, piece)| piece.outdated(&self.pictures, seen))
            .map(|(block, _)| block)
            .collect();
        self.change(text, &changed);
    }

    /// 第 `changed` 那几块重排：里面的字从原来画着的地方滑到新地方，别的块跟着让开。
    fn change(&mut self, text: &mut TextSystem, changed: &[usize]) {
        let (Some((form, sheet)), false) = (&mut self.sheet, changed.is_empty()) else {
            return;
        };
        let held = sheet.held().expect("有块要换，就不是空的");
        let was = painted_tops(sheet, &self.motion).into_iter();
        let mut was: Vec<Option<f32>> = was.map(Some).collect();
        let mut shaper = Shaper::new(text, &self.pictures, *form);
        let gone = sheet.swap(changed, &mut |block| {
            self.folds.lay(&mut shaper, &self.document, block)
        });
        let distance = sheet.hold(held);
        self.motion.carry(distance);
        for top in was.iter_mut().flatten() {
            *top += distance;
        }
        // 排的还是那些字：按字节对上。
        let fates = |block: usize, piece: &Piece| -> Vec<Fate> {
            let places = piece.glyphs().map_or_else(Vec::new, |(_, places)| places);
            (places.iter())
                .map(|place| Fate::At((block << 32) + place.byte))
                .collect()
        };
        let left = (changed.iter().zip(gone))
            .filter(|(_, piece)| piece.is_laid())
            .map(|(block, piece)| Left {
                top: was[*block].take().expect("每块都记了"),
                shade: self.motion.shade_now(*block),
                fates: fates(*block, &piece),
                piece,
            })
            .collect();
        let arrived = (changed.iter())
            .map(|block| (*block, fates(*block, sheet.piece(*block))))
            .collect();
        let moved = Moved {
            was,
            arrived,
            left,
            ..Moved::default()
        };
        self.motion.start(sheet, moved);
        self.settle_height();
    }

    /// 整篇的高跟上排好的。
    fn settle_height(&mut self) {
        if let Some((_, sheet)) = &self.sheet {
            self.motion.aim(Rect::default(), None, sheet.height());
        }
    }

    /// 整篇放大、缩小到几倍：字和缩进一起变，照给的宽重新折行。
    pub fn zoom(mut self, zoom: f32) -> Self {
        self.zoom = zoom;
        self
    }

    /// 一出现就停在 `place` 记着的地方，之后滚到哪记到哪。
    pub fn place(mut self, place: &ReadingPlace) -> Self {
        self.place = place.clone();
        self
    }

    /// 点了文章里的链接做什么；通到这篇里标题的自己滚过去。
    pub fn on_link(mut self, action: impl Fn(&mut S, &str) + 'static) -> Self {
        self.on_link = Some(Rc::new(action));
        self
    }

    /// `(x, y)`（窗口坐标）那里是哪个链接，和它从哪到哪。
    fn link_under(&self, corner: (i32, i32), x: f64, y: f64) -> Option<(&InlineLink, [Spot; 2])> {
        self.on_link.as_ref()?;
        let (_, sheet) = self.sheet.as_ref()?;
        let at = (x as f32 - corner.0 as f32, y as f32 - corner.1 as f32);
        let near = sheet.hit(at.0, at.1);
        let block = self.document.blocks().get(near.block)?;
        let (inline, start) = inline_at(block, sheet, near)?;
        link_under(sheet, &inline.links, near, at, |link| {
            [link.shown.start, link.shown.end].map(|at| Spot {
                block: near.block,
                at: start + at,
            })
        })
    }

    /// 打开链接 `to`。
    fn follow_link(&mut self, to: &str, cx: &mut EventCx<'_, S>) {
        let heading = (to.strip_prefix('#')).and_then(|anchor| self.document.heading(anchor));
        match (heading, self.on_link.clone()) {
            (Some(block), _) => {
                self.folds.reveal(block);
                self.destination = Some(block);
                cx.invalidate(Change::LAYOUT | Change::PAINT | Change::ANIMATE | Change::REVEAL);
            }
            (None, Some(open)) => cx.update(|app| open(app, to)),
            (None, None) => {}
        }
    }

    /// 选中变了：两头滑到新地方；刚选上从 `from` 那里往两边展开。没焦点时不显示选中。
    fn aim_edges(&mut self, from: Spot) {
        let Some((_, sheet)) = &self.sheet else {
            return;
        };
        let ends = self
            .selected()
            .filter(|_| self.has_focus)
            .map(|(start, end)| [start, end].map(|spot| sheet.caret(spot).0.round()));
        self.edges.aim(ends, || sheet.caret(from).0.round());
    }

    /// 选中的那一段，前头在前（空的不算）。
    fn selected(&self) -> Option<(Spot, Spot)> {
        let (anchor, focus) = self.selection?;
        (anchor != focus).then(|| (anchor.min(focus), anchor.max(focus)))
    }

    #[cfg(test)]
    pub(super) fn laid_blocks(&self) -> usize {
        self.sheet.as_ref().map_or(0, |(_, sheet)| sheet.laid())
    }

    #[cfg(test)]
    pub(super) fn selection_edges(&self) -> Option<[(f32, f32); 2]> {
        self.edges.probe()
    }

    pub(super) fn selected_text(&self) -> String {
        match (self.selected(), &self.sheet) {
            (Some((from, to)), Some(_)) => self.text_between(from, to),
            _ => String::new(),
        }
    }

    /// `from..to` 选中的字：块和块之间一个换行，收在折叠里的不算。
    fn text_between(&self, from: Spot, to: Spot) -> String {
        let mut copied = String::new();
        for index in (from.block..=to.block).filter(|block| !self.folds.is_folded(*block)) {
            let text = self.document.blocks()[index].shown_text();
            let start = if index == from.block { from.at } else { 0 };
            let end = if index == to.block { to.at } else { text.len() };
            if index > from.block {
                copied.push('\n');
            }
            copied.push_str(&text[start..end]);
        }
        copied
    }

    /// 整篇看得见的最后一个位置。
    fn end(&self) -> Spot {
        let blocks = self.document.blocks();
        let last = (0..blocks.len()).rfind(|block| !self.folds.is_folded(*block));
        last.map_or(Spot::default(), |block| Spot {
            block,
            at: blocks[block].shown_text().len(),
        })
    }

    fn copy(&self, cx: &mut EventCx<'_, S>) {
        if self.selected().is_some() {
            cx.copy(Transfer::Text(self.selected_text()));
        }
    }

    fn select_all(&mut self, cx: &mut EventCx<'_, S>) {
        // 从光标那头（没选过是按下的地方）往两边展开。
        let from = self.selection.map_or(self.pressed, |(_, focus)| focus);
        self.selection = Some((Spot::default(), self.end()));
        self.aim_edges(from);
        cx.select_primary(&self.selected_text());
        cx.invalidate(Change::ANIMATE);
    }

    fn current_mark(&self) -> Option<&Mark> {
        let marks = self.marks.as_ref()?;
        marks.all.get(marks.current?)
    }

    /// `mark` 那几个字在每一排上占的地方。
    fn mark_rows(&self, sheet: &Sheet, mark: &Mark, stage: &impl Stage) -> Vec<Rect> {
        sheet
            .unit_span(&self.document, mark.unit, mark.range.clone())
            .map(|(from, to)| sheet.rows(from, to, from.block..to.block + 1, stage))
            .unwrap_or_default()
    }

    /// 看得见的字（从 `first` 到 `last`）里要垫的底色（相对整篇的左上角）。
    fn tinted(&self, palette: &Palette, [first, last]: [Spot; 2]) -> Vec<(Rect, Color)> {
        let (Some(marks), Some((_, sheet))) = (&self.marks, &self.sheet) else {
            return Vec::new();
        };
        let span = |mark: &Mark| sheet.unit_span(&self.document, mark.unit, mark.range.clone());
        let before =
            (marks.all).partition_point(|mark| span(mark).is_some_and(|(_, to)| to <= first));
        marks.all[before..]
            .iter()
            .enumerate()
            .take_while(|(_, mark)| span(mark).is_some_and(|(from, _)| from < last))
            .flat_map(|(offset, mark)| {
                let color = (marks.tint)(palette, marks.current == Some(before + offset));
                let rows = self.mark_rows(sheet, mark, &self.motion).into_iter();
                rows.map(move |rect| (rect, color))
            })
            .collect()
    }

    /// 选中底色每一行的左、上、右、下，`shown` 是看得见的那几块。
    fn selection_rows(&self, sheet: &Sheet, shown: Range<usize>) -> Vec<[f32; 4]> {
        let Some((from, to)) = self.selected().filter(|_| self.has_focus) else {
            return Vec::new();
        };
        sheet.selection_rows(from, to, shown, &self.motion, &self.edges)
    }

    /// `(x, y)`（窗口坐标）那里能点的。
    fn under(&self, corner: (i32, i32), x: f64, y: f64) -> Option<Pointed> {
        let (_, sheet) = self.sheet.as_ref()?;
        let within = (x as f32 - corner.0 as f32, y as f32 - corner.1 as f32);
        let picture = sheet.picture_waiting_at(within.0, within.1);
        let link = || self.link_under(corner, x, y);
        picture
            .or_else(|| link().map(|(_, [from, to])| Pointed::Link(from, to)))
            .or_else(|| sheet.fold_at(within.1).map(Pointed::Fold))
    }

    /// 指针在 `(x, y)`（窗口坐标）时离它最近的位置。
    fn hit(&self, cx: &EventCx<'_, S>, x: f64, y: f64) -> Option<Spot> {
        let (_, sheet) = self.sheet.as_ref()?;
        let bounds = cx.bounds();
        let y = sheet.in_sight(y as f32 - bounds.y as f32);
        Some(sheet.hit(x as f32 - bounds.x as f32, y))
    }
}

impl<S: 'static> Widget<S> for MarkdownView<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: MarkdownView<S> = newer(newer_widget);
        self.on_link = incoming.on_link;
        let current = self.current_mark().cloned();
        let marked = self.marks.as_ref().map(|marks| Arc::clone(&marks.all));
        self.marks = incoming.marks;
        let mut change = Change::paint_if(
            &(marked, current.clone()),
            &(
                self.marks.as_ref().map(|marks| Arc::clone(&marks.all)),
                self.current_mark().cloned(),
            ),
        );
        change |= Change::layout_if(&self.zoom, &incoming.zoom);
        self.zoom = incoming.zoom;
        if !self.pictures.same(&incoming.pictures) {
            self.pictures = incoming.pictures;
            self.sheet = None;
            change |= Change::LAYOUT | Change::PAINT;
        } else if self.pictures_seen != self.pictures.revision() {
            change |= Change::LAYOUT | Change::PAINT;
        }
        if !Arc::ptr_eq(&self.document, &incoming.document) {
            self.folds = self.folds.carried_on(&incoming.document);
            self.document = incoming.document;
            self.place = incoming.place;
            self.destination = None;
            self.sheet = None;
            self.selection = None;
            self.edges.aim(None, || 0.0);
            change |= Change::LAYOUT | Change::PAINT;
        }
        if self.current_mark().is_some() && self.current_mark() != current.as_ref() {
            self.reveal_mark();
            self.destination = None;
            // 重新排版时先把那一处附近排好（[`Widget::unfold`]），滚到哪才算得准。
            change |= Change::REVEAL | Change::LAYOUT;
        }
        change
    }

    fn wants_reveal(&self) -> bool {
        self.current_mark().is_some()
    }

    fn reveal_area(&self, bounds: Rect) -> Option<Rect> {
        let (form, sheet) = self.sheet.as_ref()?;
        if let Some(block) = self.destination {
            let margin = REVEAL_MARGIN * form.scale() / self.zoom;
            return Some(sheet.page_from(block, (bounds.x, bounds.y), margin));
        }
        let first = *self
            .mark_rows(sheet, self.current_mark()?, &Still)
            .first()?;
        Some(first.translate(bounds.x, bounds.y))
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let menu = self
            .menu
            .panel(Editing::ReadOnly, self.selected().is_some());
        Children::New(menu.into_iter().collect())
    }

    fn frame(&self) -> Frame {
        Frame {
            width: fill(),
            height: Length::Hug,
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        self.menu.sync_labels(cx);
        let width = constraints.max.width;
        let form = Form::of(cx, width).zoomed(self.zoom);
        if self.sheet.as_ref().is_none_or(|(was, _)| *was != form) {
            // 换了排法：露出来的重排（[`Widget::unfold`]），正看着的停在原处；选中的位置还按块、字节记着，照样对。
            let mut sheet = Sheet::new(form);
            let blocks = self.document.blocks().iter().enumerate();
            let guess = |(index, block)| match self.folds.is_folded(index) {
                true => Piece::folded(),
                false => Piece::guess(&form, block),
            };
            sheet.put(0, blocks.map(guess).collect());
            match (&self.sheet, self.place.get()) {
                (Some((_, old)), _) => sheet.stay_as(old),
                (None, Some(place)) => sheet.stay_at(place),
                (None, None) => {}
            }
            self.pictures_seen = self.pictures.revision();
            self.motion.aim(Rect::default(), None, sheet.height());
            self.motion.land();
            self.sheet = Some((form, sheet));
        } else {
            if self.pictures_seen != self.pictures.revision() {
                self.take_pictures(cx.text());
            }
            self.follow_folds(cx.text(), None);
        }
        if self.motion.is_moving() {
            cx.animate();
        }
        cx.unfold_in_sight();
        let height = self.motion.height();
        cx.set_float(
            self.menu
                .panel(Editing::ReadOnly, self.selected().is_some()),
        );
        constraints.fit(
            Widget::<S>::frame(self),
            Extent::new(width, height.ceil()),
            cx.scale(),
        )
    }

    fn unfold(&mut self, sight: Range<f32>, text: &mut TextSystem) -> Option<f32> {
        let marked = self
            .current_mark()
            .and_then(|mark| self.document.block_of_unit(mark.unit));
        let goal = self.destination.or(marked);
        let selected = self.selected();
        let (form, sheet) = self.sheet.as_mut()?;
        let unseen = |sheet: &Sheet| {
            selected.is_some_and(|(from, to)| {
                [from, to]
                    .iter()
                    .any(|spot| !sheet.piece(spot.block).is_laid())
            })
        };
        let was_unseen = unseen(sheet);
        let mut shaper = Shaper::new(text, &self.pictures, *form);
        let moved = sheet.unfold(sight, goal, &mut |block| {
            self.folds.lay(&mut shaper, &self.document, block)
        });
        if let Some(distance) = moved {
            self.motion.follow(distance, sheet.height());
        }
        if let Some(place) = sheet.place() {
            self.place.seen(place);
        }
        if moved.is_some() && was_unseen {
            // 选中的那头这才排出来：底色直接铺到那里，不从别处滑过来。
            self.aim_edges(self.pressed);
            self.edges.land();
            self.painted = self.edges.places();
        }
        moved
    }

    fn reach(&self) -> f32 {
        (self.sheet.as_ref()).map_or(0.0, |(form, sheet)| {
            sheet.overhang() * self.zoom / form.scale()
        })
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let Some((_, sheet)) = &self.sheet else {
            return;
        };
        let bounds = cx.bounds;
        let cx_palette = cx.theme.palette;
        sheet.paint(
            painter,
            cx,
            bounds,
            |letters| self.tinted(&cx_palette, letters),
            |shown| self.selection_rows(sheet, shown),
            &self.motion,
        );
        self.motion.paint_folding(sheet, painter, cx, bounds);
        self.motion.paint_ghosts(sheet, painter, cx, bounds);
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        if self.menu.open_on(event, cx) {
            cx.request_focus();
            return Status::Handled;
        }
        if self.menu.close_on(event, cx) {
            return Status::Handled;
        }
        if !self.dragging {
            let bounds = cx.bounds();
            let under = pointer_at(event).and_then(|(x, y)| self.under((bounds.x, bounds.y), x, y));
            if point(event, cx, &mut self.motion, &self.pictures, under) {
                return Status::Handled;
            }
        }
        match EditCommand::of(event) {
            Some(EditCommand::Copy) => self.copy(cx),
            Some(EditCommand::SelectAll) => self.select_all(cx),
            _ => {}
        }
        match event {
            Event::PointerPressed {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                cx.request_focus();
                self.destination = None;
                let (Some(spot), Some((_, sheet))) = (self.hit(cx, *x, *y), &self.sheet) else {
                    return Status::Handled;
                };
                // 折叠的标题一下一下地点就是开、收、开，不算双击选词。
                let clicks = match sheet.fold_at(y_within(cx, *y)) {
                    Some(_) => 1,
                    None => self.clicks.press(cx, *x, *y),
                };
                // 按着 Shift 单击：从原来选中的那头扩到这里。
                let anchor = self.selection.map(|(anchor, _)| anchor);
                self.stretch = match (cx.modifiers().shift, anchor, clicks) {
                    (true, Some(anchor), 1) => Stretch::press(1, anchor, sheet),
                    _ => Stretch::press(clicks, spot, sheet),
                };
                self.selection = Some(match clicks {
                    1 => self.stretch.to(spot, sheet),
                    _ => self.stretch.origin,
                });
                self.pressed = spot;
                self.aim_edges(spot);
                self.dragging = true;
                cx.capture_pointer();
                cx.invalidate(Change::ANIMATE);
                Status::Handled
            }
            Event::PointerMoved { x, y } if self.dragging => {
                if let (Some(spot), Some((_, sheet))) = (self.hit(cx, *x, *y), &self.sheet) {
                    self.selection = Some(self.stretch.to(spot, sheet));
                    self.aim_edges(self.pressed);
                    cx.invalidate(Change::ANIMATE);
                }
                Status::Handled
            }
            Event::PointerReleased { x, y, .. } if self.dragging => {
                self.dragging = false;
                let bounds = cx.bounds();
                // 按下、松开都在它上面，没拖着选、不是双击。
                let link = self
                    .link_under((bounds.x, bounds.y), *x, *y)
                    .filter(|(_, [from, to])| {
                        self.selected().is_none() && (*from..=*to).contains(&self.pressed)
                    })
                    .map(|(link, _)| Arc::clone(&link.to));
                if let Some(to) = link {
                    self.follow_link(&to, cx);
                    return Status::Handled;
                }
                let fold = (self.sheet.as_ref())
                    .and_then(|(_, sheet)| sheet.fold_at(y_within(cx, *y)))
                    .filter(|fold| *fold == self.pressed.block && self.selected().is_none());
                match fold {
                    Some(title) => {
                        self.folds.turn(title);
                        self.follow_folds(cx.text(), Some(title));
                        cx.invalidate(Change::LAYOUT | Change::PAINT | Change::ANIMATE);
                    }
                    None => cx.select_primary(&self.selected_text()),
                }
                Status::Handled
            }
            Event::Key(input) if input.modifiers.ctrl && input.text.as_deref() == Some("a") => {
                self.select_all(cx);
                Status::Handled
            }
            Event::Key(input) if crate::widgets::text_input::clipboard_key(input) == Some('c') => {
                self.copy(cx);
                Status::Handled
            }
            Event::Command(_) => Status::Handled,
            Event::PressedElsewhere => {
                cx.release_focus();
                Status::Handled
            }
            Event::Focused(focused) => {
                self.has_focus = *focused;
                self.aim_edges(self.pressed);
                cx.invalidate(Change::PAINT | Change::ANIMATE);
                Status::Ignored
            }
            _ => Status::Ignored,
        }
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let running = self.edges.step(seconds);
        let places = self.edges.places();
        let mut animation = self.motion.step(seconds);
        animation.change |= Change::paint_if(&self.painted, &places);
        animation.running |= running;
        self.painted = places;
        animation
    }

    fn pointer_shape(&self) -> PointerShape {
        self.motion.pointing.shape()
    }

    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<Node> {
        Some(Node::new(Role::Document))
    }

    fn accessible_parts(&self, cx: &AccessCx<'_, S>) -> Vec<Node> {
        let Some((_, sheet)) = &self.sheet else {
            return Vec::new();
        };
        let bounds = cx.bounds();
        let blocks = self.document.blocks().iter();
        let blocks = blocks.map(|block| (Some(block), block.shown_text()));
        sheet.parts((bounds.x, bounds.y), blocks)
    }
}

crate::into_element!(generic MarkdownView);

/// 每一块、最后再加整篇的下沿，现在画在多高。
fn painted_tops(sheet: &Sheet, motion: &Motion) -> Vec<f32> {
    let blocks = 0..=sheet.pieces().count();
    let painted = blocks.map(|block| sheet.top_of(block) + motion.drift_now(block));
    painted.collect()
}

/// 窗口里的 `y` 离整篇的上沿多远。
fn y_within<S>(cx: &EventCx<'_, S>, y: f64) -> f32 {
    y as f32 - cx.bounds().y as f32
}

/// 按下以后拖着选：单击一个字一个字地扩，双击按词、三击按块扩，按下时选的那个词、那一块一直选着。
#[derive(Clone, Copy, Debug, Default)]
struct Stretch {
    origin: (Spot, Spot),
    grain: Grain,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Grain {
    #[default]
    Grapheme,
    Word,
    Block,
}

impl Stretch {
    fn press(clicks: u8, spot: Spot, sheet: &Sheet) -> Self {
        let grain = match clicks {
            1 => Grain::Grapheme,
            2 => Grain::Word,
            _ => Grain::Block,
        };
        Self {
            origin: grain.around(spot, sheet),
            grain,
        }
    }

    /// 拖到 `spot`：选中的两头（不动的那头，光标那头）。
    fn to(&self, spot: Spot, sheet: &Sheet) -> (Spot, Spot) {
        let reached = self.grain.around(spot, sheet);
        if reached.0 < self.origin.0 {
            (self.origin.1, reached.0)
        } else {
            (self.origin.0, reached.1.max(self.origin.1))
        }
    }
}

impl Grain {
    fn around(self, spot: Spot, sheet: &Sheet) -> (Spot, Spot) {
        let range = match self {
            Grain::Grapheme => spot.at..spot.at,
            Grain::Word => sheet.word_at(spot),
            Grain::Block => sheet.line_at(spot),
        };
        (
            Spot {
                block: spot.block,
                at: range.start,
            },
            Spot {
                block: spot.block,
                at: range.end,
            },
        )
    }
}

#[path = "view_folds.rs"]
mod folds;

use folds::Folds;
