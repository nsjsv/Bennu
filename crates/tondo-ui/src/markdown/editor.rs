//! Markdown 编辑器（[`super::markdown_editor`]）：照所见即所得的样子改一篇 [`Draft`]。光标所在那块照原文显示（符号淡、
//! 别的照格式），别的块显示渲染好的样子，块和块之间光标能停的空行单独显示（[`super::segments`]）。打字、删、撤销都在
//! 原文上做（[`tondo::TextEdit`]）；每改一次只重新解析、当场重排改到的那几块，存回去的原文只动了改到的字节。
//! 事件见 `editor_input.rs`，几个键在原文上做什么见 `editor_rules.rs`。

use std::borrow::Cow;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use tondo::accesskit::{Action, Node, Role};
use tondo::{Color, Painter, PointerShape, Rect, TextSystem};

use super::collect::line_start;
use super::draft::{Draft, DraftState};
use super::editor_drag::{Held, FLOATING};
use super::editor_motion::Motion;
use super::editor_pieces::{Laid, Script, Shift};
use super::pictures::Pictures;
use super::segments::{find, segments, Found, Places, Segment};
use super::sheet::{Form, Spot};
use super::{LinkAction, ReadingPlace};
use crate::runtime::REVEAL_MARGIN;
use crate::theme::Palette;
use crate::units::{fill, Constraints, Edges, Extent, Frame};
use crate::widget::{
    newer, AccessCx, Animation, Change, Children, Event, EventCx, LayoutCx, PaintCx, Status, Widget,
};
use crate::widgets::edit_menu::{EditMenu, Editing};
use crate::widgets::press::{Clicks, Stretch};

/// 光标多宽（逻辑像素）。
const CARET: f32 = 2.0;

type EditAction<S> = Rc<dyn Fn(&mut S)>;
/// 拖进来、粘贴的文件（`file://` 开头的地址）写成什么。
type FileWriter = Rc<dyn Fn(&[String]) -> String>;

/// 编辑器里标出来的几处（查找的匹配）。
#[derive(Clone)]
pub struct Marked {
    /// 在原文里的范围，按先后，不重叠。
    pub all: Arc<[Range<usize>]>,
    /// 当前那一处是第几个。
    pub current: Option<usize>,
    /// 底色照主题和是不是当前那处给。
    pub tint: fn(&Palette, bool) -> Color,
}

pub struct MarkdownEditor<S: 'static> {
    pub(super) draft: Draft,
    pub(super) on_edit: Option<EditAction<S>>,
    pub(super) on_link: Option<LinkAction<S>>,
    pub(super) write_files: Option<FileWriter>,
    /// 点了 `#标题` 要滚到最上面的是第几段。
    pub(super) destination: Option<usize>,
    zoom: f32,
    place: ReadingPlace,
    pub(super) pictures: Pictures,
    /// 排好的照着图第几次交回来的样子（[`Pictures::revision`]）。
    pub(super) pictures_seen: u64,
    pub(super) keeps_focus: bool,
    /// 字离四边多远（逻辑像素）。
    margins: Edges,
    pub(super) segments: Vec<Segment>,
    /// 分段时文章改到第几次、光标在哪一行的行首：都没变不用重新分段。
    segmented: Option<(u64, usize)>,
    /// 照原文显示的那一段：光标所在的块。拖着选的时候分段、这一块都停在按下时的样子，松开再换：不然块在指针底下
    /// 一会儿展开一会儿收起。
    pub(super) shown: Option<usize>,
    /// 按原文哪个位置露出符号（光标碰着的那些）：和分段一样，拖着的时候停在按下时那里。
    pub(super) reveal_at: usize,
    pub(super) laid: Option<Laid>,
    /// 排的是应用第几次换的那一篇（[`Draft::rewrite`]）。
    rewrites: u64,
    /// 跟到了应用第几次选中的（[`Draft::select`]）。
    jumps: u64,
    /// 应了应用第几次要它拿键盘的（[`Draft::take_keyboard`]）。
    keyboard_asks: u64,
    marked: Option<Marked>,
    pub(super) has_focus: bool,
    pub(super) clicks: Clicks,
    pub(super) stretch: Stretch,
    /// 按着指针在做什么（拖着选、拖着挪字）。
    pub(super) held: Option<Held>,
    /// 按着时指针在哪（窗口坐标）、上一次自动滚到什么时候。
    pub(super) pointer: (f64, f64),
    pub(super) scrolled_at: Option<Instant>,
    /// 拖着的东西放下会落在原文哪里（拖着挪的字、别处拖进来的）：光标画在这里。
    pub(super) drop_at: Option<usize>,
    /// 拖出窗口的那段原文：拖回来放下时是挪，不是再插一份。
    pub(super) exported: Option<Range<usize>>,
    /// 刚拖着挪了一段字：重排时字照挪的样子飞过去。
    pub(super) moved: Option<Shift>,
    /// 连着按上下键时想停在的横坐标。
    pub(super) column: Option<f32>,
    /// 最近一次按下在原文哪里：双击、三击按它选（第一下按下以后那一块换成了原文，同一个地方的字挪了）。
    pub(super) pressed: usize,
    pub(super) menu: EditMenu,
    pub(super) motion: Motion,
}

/// 照 `draft` 编辑的编辑器。
pub(super) fn editor<S: 'static>(draft: &Draft) -> MarkdownEditor<S> {
    MarkdownEditor {
        draft: draft.clone(),
        on_edit: None,
        on_link: None,
        write_files: None,
        destination: None,
        zoom: 1.0,
        place: ReadingPlace::default(),
        pictures: Pictures::default(),
        pictures_seen: 0,
        keeps_focus: false,
        margins: Edges::ZERO,
        segments: Vec::new(),
        segmented: None,
        shown: None,
        reveal_at: 0,
        laid: None,
        rewrites: draft.state().rewrites(),
        jumps: draft.state().jumps(),
        keyboard_asks: draft.state().keyboard_asks(),
        marked: None,
        has_focus: false,
        clicks: Clicks::default(),
        stretch: Stretch::default(),
        held: None,
        pointer: (0.0, 0.0),
        scrolled_at: None,
        drop_at: None,
        exported: None,
        moved: None,
        column: None,
        pressed: 0,
        menu: EditMenu::default(),
        motion: Motion::new(),
    }
}

impl<S: 'static> MarkdownEditor<S> {
    /// 改了原文以后做什么（标题上标出没存）。
    pub fn on_edit(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_edit = Some(Rc::new(action));
        self
    }

    /// 点了文章里的链接做什么；通到这篇里标题的自己跳过去。光标碰着、露出了原文的，点它是放光标，按着 Ctrl 才是打开。
    pub fn on_link(mut self, action: impl Fn(&mut S, &str) + 'static) -> Self {
        self.on_link = Some(Rc::new(action));
        self
    }

    /// 拖进来、粘贴的文件写成什么（`file://` 开头的地址交给 `write`）；代码块里照样是地址，一个一行。
    pub fn write_files(mut self, write: impl Fn(&[String]) -> String + 'static) -> Self {
        self.write_files = Some(Rc::new(write));
        self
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

    /// 文章里的图向它要。
    pub fn pictures(mut self, pictures: &Pictures) -> Self {
        self.pictures = pictures.clone();
        self
    }

    /// 垫上底色的几处。
    pub fn marked(mut self, marked: Marked) -> Self {
        self.marked = Some(marked);
        self
    }

    /// 字离四边多远。留出来的空白也归它：点在那里和点在离得最近的字上一样。
    pub fn margins(mut self, margins: impl Into<Edges>) -> Self {
        self.margins = margins.into();
        self
    }

    /// 窗口里就它要打字：一出现键盘就给它，点了别的地方（按钮、顶栏）也不交出去。
    pub fn keep_focus(mut self) -> Self {
        self.keeps_focus = true;
        self
    }

    /// 原文、光标变了以后：重新解析改到的、重新分段、定哪块照原文显示，排过的话当场重排变了的那几块（下一帧之前
    /// 输入法问光标在哪、指针点在哪个字上都答得上）。返回原文改没改、重排了没有。
    pub(super) fn refresh(&mut self, text: &mut TextSystem) -> (bool, bool) {
        let synced = self.draft.state_mut().sync();
        if let (Some((change, splice)), Some(laid)) = (&synced, &mut self.laid) {
            laid.forget(change, splice);
        }
        let edited = synced.is_some();
        if edited {
            self.held = None;
        }
        if !self.holding() {
            self.segment();
        }
        let shift = (synced.as_ref())
            .map(|(change, _)| self.moved.take().unwrap_or(Shift::Change(*change)));
        let splice = synced.as_ref().map(|(_, splice)| splice);
        let relaid = self.relay(text, shift.as_ref().zip(splice), None);
        self.aim();
        (edited, relaid)
    }

    fn segment(&mut self) {
        let state = self.draft.state();
        let (source, caret) = (state.edit.text(), state.edit.cursor());
        let key = (state.revision(), line_start(source, caret));
        if self.segmented != Some(key) {
            self.segments = segments(&state.document, source, caret);
            self.segmented = Some(key);
        }
        self.shown = match find(&state.document, &self.segments, caret) {
            Found::In(index) => matches!(self.segments[index], Segment::Block(_)).then_some(index),
            Found::Between(..) => None,
        };
        self.reveal_at = caret;
    }

    /// 光标、选中、整篇的高换目标，从下一帧起滑过去；刚选上从光标那里往两边展开。没焦点时光标、选中看不见，直接到位。
    pub(super) fn aim(&mut self) {
        let (Some(laid), Some(caret)) = (&self.laid, self.caret_rect()) else {
            return;
        };
        let ends = {
            let state = self.draft.state();
            let places = places(&self.segments, self.shown, &state, laid);
            let x = |at: usize| laid.sheet.caret(places.spot(at)).0.round();
            (state.edit.selection())
                .filter(|_| self.has_focus)
                .map(|range| [x(range.start), x(range.end)])
        };
        self.motion.aim(caret, ends, laid.sheet.height());
        if !self.has_focus {
            self.motion.land_caret();
        }
    }

    /// 光标最后停的那一道竖线（物理像素，相对编辑器的左上角）。
    fn caret_rect(&self) -> Option<Rect> {
        let laid = self.laid.as_ref()?;
        let state = self.draft.state();
        let places = places(&self.segments, self.shown, &state, laid);
        // 拖着东西时光标画在落点。
        let spot = match self.drop_at {
            Some(at) => places.spot(at),
            None => caret_spot(&places, &state),
        };
        let (x, top, height) = laid.sheet.caret(spot);
        Some(Rect::new(
            x.round() as i32,
            top.round() as i32,
            (CARET * laid.form.scale()).round().max(1.0) as i32,
            height.round() as i32,
        ))
    }

    /// 没排的排好一些（`unfold`）：光标、高跟着挪，选中的那头这才排出来的直接铺到那里。
    pub(super) fn unfold_with<T>(
        &mut self,
        unfold: impl FnOnce(&mut Laid, &Script<'_>, usize) -> T,
    ) -> Option<T> {
        let caret = self.caret_rect()?;
        let unseen = self.selection_unseen();
        let laid = self.laid.as_mut()?;
        let state = self.draft.state();
        let near_caret = match find(&state.document, &self.segments, state.edit.cursor()) {
            Found::In(index) => index,
            Found::Between(before, after) => before.or(after)?,
        };
        let script = Script {
            state: &state,
            pictures: &self.pictures,
            reveal_at: self.reveal_at,
        };
        let unfolded = unfold(laid, &script, near_caret);
        drop(state);
        let height = laid.sheet.height();
        let moved = self.caret_rect()?.y - caret.y;
        self.motion.follow(moved as f32, height);
        if unseen {
            self.aim();
            self.motion.land_edges();
        }
        Some(unfolded)
    }

    /// 选中的开头或结尾那一块还没排。
    fn selection_unseen(&self) -> bool {
        let state = self.draft.state();
        let (Some(laid), Some(range)) = (&self.laid, state.edit.selection()) else {
            return false;
        };
        let places = places(&self.segments, self.shown, &state, laid);
        [range.start, range.end]
            .iter()
            .any(|at| !laid.sheet.piece(places.spot(*at).block).is_laid())
    }

    /// [`Self::place`] 记着的那一块是第几段。
    fn segment_in_place(&self) -> Option<(usize, f32)> {
        let (block, offset) = self.place.get()?;
        let shown = |segment: &Segment| segment.blocks().contains(&block);
        Some((self.segments.iter().position(shown)?, offset))
    }

    /// 露着的头一段记进 [`Self::place`]；是块和块之间的一行时记它后面那一块，离多远照旧。
    fn note_place(&self) {
        let Some((from, offset)) = self.laid.as_ref().and_then(|laid| laid.sheet.place()) else {
            return;
        };
        let block = (self.segments[from..].iter()).find_map(|segment| segment.blocks().next());
        if let Some(block) = block {
            self.place.seen((block, offset));
        }
    }

    /// 占着 `bounds` 时字排在哪一块里。
    pub(super) fn page(&self, bounds: Rect, scale: f32) -> Rect {
        let [top, right, bottom, left] = self.margins_in(scale);
        Rect::from_edges(
            bounds.x + left,
            bounds.y + top,
            bounds.right() - right,
            bounds.bottom() - bottom,
        )
    }

    /// 上、右、下、左各留多少物理像素。
    pub(super) fn margins_in(&self, scale: f32) -> [i32; 4] {
        let Edges {
            top,
            right,
            bottom,
            left,
        } = self.margins;
        [top, right, bottom, left].map(|edge| (edge * scale).round() as i32)
    }

    /// 指针在 `(x, y)`（窗口坐标）时离它最近的原文位置；最后一行下面的空白都是末尾。
    pub(super) fn hit(&self, bounds: Rect, x: f64, y: f64) -> Option<usize> {
        let laid = self.laid.as_ref()?;
        let state = self.draft.state();
        let page = self.page(bounds, laid.form.scale());
        let y = laid.sheet.in_sight(y as f32 - page.y as f32);
        if y >= laid.sheet.height() {
            return Some(state.edit.text().len());
        }
        let spot = laid.sheet.hit(x as f32 - page.x as f32, y);
        Some(places(&self.segments, self.shown, &state, laid).source(spot))
    }

    /// 看得见的字（从 `first` 到 `last`）里要垫的底色（相对整篇的左上角）。
    fn tinted(
        &self,
        places: &Places<'_>,
        palette: &Palette,
        [first, last]: [Spot; 2],
    ) -> Vec<(Rect, Color)> {
        let Some(marked) = &self.marked else {
            return Vec::new();
        };
        let (start, end) = (places.source(first), places.source(last));
        let shown = first.block..last.block + 1;
        let from = marked.all.partition_point(|one| one.end <= start);
        let within = (marked.all.iter().enumerate().skip(from))
            .take_while(|(_, one)| one.start < end)
            .flat_map(|(index, one)| {
                let color = (marked.tint)(palette, marked.current == Some(index));
                let (from, to) = (places.spot(one.start), places.spot(one.end));
                let rows = (places.laid.sheet).rows(from, to, shown.clone(), &self.motion);
                rows.into_iter().map(move |rect| (rect, color))
            });
        within.collect()
    }

    pub(super) fn has_selection(&self) -> bool {
        self.draft.state().edit.selection().is_some()
    }

    /// 选中的原文（复制、进主选区）。
    pub(super) fn selected_text(&self) -> String {
        self.draft.state().edit.selected_text().to_owned()
    }
}

/// 原文位置和排好的位置互换用的。
pub(super) fn places<'a>(
    segments: &'a [Segment],
    shown: Option<usize>,
    state: &'a DraftState,
    laid: &'a Laid,
) -> Places<'a> {
    Places {
        document: &state.document,
        segments,
        shown,
        laid,
        preedit: state
            .edit
            .preedit()
            .map(|preedit| (state.edit.cursor(), preedit.text.len())),
    }
}

/// 光标画在哪：正在拼字时在拼的字里输入法标的地方。
pub(super) fn caret_spot(places: &Places<'_>, state: &DraftState) -> Spot {
    let mut spot = places.spot(state.edit.cursor());
    if let Some(preedit) = state.edit.preedit() {
        let len = preedit.text.len();
        spot.at += preedit.cursor.map_or(len, |(_, end)| end.min(len));
    }
    spot
}

impl<S: 'static> Widget<S> for MarkdownEditor<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: MarkdownEditor<S> = newer(newer_widget);
        if self.draft.same(&incoming.draft) {
            self.on_edit = incoming.on_edit;
            self.on_link = incoming.on_link;
            self.write_files = incoming.write_files;
            let mut change = Change::layout_if(
                &(self.zoom, self.margins),
                &(incoming.zoom, incoming.margins),
            );
            self.zoom = incoming.zoom;
            self.margins = incoming.margins;
            if self.rewrites != incoming.rewrites || !self.pictures.same(&incoming.pictures) {
                self.rewrites = incoming.rewrites;
                self.pictures = incoming.pictures;
                self.laid = None;
                self.held = None;
                change |= Change::LAYOUT | Change::PAINT;
            }
            if self.pictures_seen != self.pictures.revision() {
                change |= Change::LAYOUT | Change::PAINT;
            }
            if self.jumps != incoming.jumps {
                change |= Change::LAYOUT | Change::PAINT | Change::REVEAL;
            }
            if std::mem::replace(&mut self.keyboard_asks, incoming.keyboard_asks)
                != incoming.keyboard_asks
            {
                change |= Change::FOCUS;
            }
            let of = |marked: &Option<Marked>| {
                (marked.as_ref()).map(|marked| (Arc::as_ptr(&marked.all), marked.current))
            };
            change |= Change::paint_if(&of(&self.marked), &of(&incoming.marked));
            self.marked = incoming.marked;
            return change;
        }
        // 换了一篇：从头来，焦点还在。
        let has_focus = self.has_focus;
        *self = incoming;
        self.has_focus = has_focus;
        Change::LAYOUT | Change::PAINT
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let menu = self.menu.panel(Editing::Editable, self.has_selection());
        Children::New(menu.into_iter().collect())
    }

    fn frame(&self) -> Frame {
        Frame {
            width: fill(),
            height: fill(),
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        self.menu.sync_labels(cx);
        let width = constraints.max.width;
        // 折行的宽不取整：和预览里同样留边的那份折得一样。
        let page = width - self.margins.horizontal() * cx.scale();
        let form = Form::of(cx, page).zoomed(self.zoom);
        if self.laid.as_ref().is_none_or(|laid| laid.form != form) {
            // 换了排法：露出来的重排（[`Widget::unfold`]），正看着的停在原处；光标、选中、高直接到新地方，不从旧排法里
            // 飞过来。
            let old = self.laid.replace(Laid::new(form));
            self.refresh(cx.text());
            let place = self.segment_in_place();
            if let Some(laid) = &mut self.laid {
                match (old, place) {
                    (Some(old), _) => laid.sheet.stay_as(&old.sheet),
                    (None, Some(place)) => laid.sheet.stay_at(place),
                    (None, None) => {}
                }
            }
            self.pictures_seen = self.pictures.revision();
            self.motion.land();
        } else if self.pictures_seen != self.pictures.revision() {
            self.take_pictures(cx.text());
        }
        let jumps = self.draft.state().jumps();
        if std::mem::replace(&mut self.jumps, jumps) != jumps {
            self.destination = None;
            self.refresh(cx.text());
        }
        if self.motion.is_moving() {
            cx.animate();
        }
        cx.unfold_in_sight();
        cx.set_float(self.menu.panel(Editing::Editable, self.has_selection()));
        let [top, _, bottom, _] = self.margins_in(cx.scale());
        let height = self.motion.height().ceil() + (top + bottom) as f32;
        constraints.fit(
            Widget::<S>::frame(self),
            Extent::new(width, height),
            cx.scale(),
        )
    }

    fn unfold(&mut self, sight: Range<f32>, text: &mut TextSystem) -> Option<f32> {
        let [top, ..] = self.margins_in(self.laid.as_ref()?.form.scale());
        let sight = sight.start - top as f32..sight.end - top as f32;
        let moved =
            self.unfold_with(|laid, script, goal| laid.unfold(sight, goal, text, script))?;
        self.note_place();
        moved
    }

    fn wants_focus(&self) -> bool {
        self.keeps_focus
    }

    fn reveal_area(&self, bounds: Rect) -> Option<Rect> {
        let (Some(segment), Some(laid)) = (self.destination, &self.laid) else {
            return self.text_cursor(bounds);
        };
        let page = self.page(bounds, laid.form.scale());
        let margin = REVEAL_MARGIN * laid.form.scale() / self.zoom;
        Some((laid.sheet).page_from(segment, (page.x, page.y), margin))
    }

    fn reach(&self) -> f32 {
        (self.laid.as_ref()).map_or(0.0, |laid| {
            laid.sheet.overhang() * self.zoom / laid.form.scale()
        })
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let Some(laid) = &self.laid else {
            return;
        };
        let state = self.draft.state();
        let places = places(&self.segments, self.shown, &state, laid);
        let page = self.page(cx.bounds, laid.form.scale());
        let selection = state.edit.selection().filter(|_| self.has_focus);
        let rows = |shown: Range<usize>| {
            let Some(range) = &selection else {
                return Vec::new();
            };
            let (from, to) = (places.spot(range.start), places.spot(range.end));
            let edges = self.motion.selection_edges();
            laid.sheet
                .selection_rows(from, to, shown, &self.motion, edges)
        };
        let palette = cx.theme.palette;
        laid.sheet.paint(
            painter,
            cx,
            page,
            |letters| self.tinted(&places, &palette, letters),
            rows,
            &self.motion,
        );
        self.motion.paint_ghosts(&laid.sheet, painter, cx, page);
        if let Some(preedit) = state.edit.preedit() {
            // 正在拼的字下面一道细线，和已经上屏的分开。
            let start = places.spot(state.edit.cursor());
            let end = Spot {
                at: start.at + preedit.text.len(),
                ..start
            };
            let thickness = cx.px(1.5).round().max(1.0) as i32;
            let block = start.block..start.block + 1;
            for line in laid.sheet.rows(start, end, block, &self.motion) {
                let line = line.translate(page.x, page.y);
                let baseline = line.bottom() - cx.px(4.0).round() as i32;
                painter.fill_rect(
                    Rect::new(line.x, baseline, line.width, thickness),
                    cx.theme.palette.text,
                );
            }
        }
        for (kept, at) in self.floating() {
            kept.paint(painter, cx.text, &cx.theme.palette, at, FLOATING);
        }
        // 拖着东西时落点的光标一直亮着（别处拖进来的时候编辑器还没焦点）。
        let (alpha, dropping) = match self.drop_at {
            Some(_) => (1.0, true),
            None => (self.motion.caret_alpha(), false),
        };
        if (selection.is_none() || dropping) && alpha > 0.0 {
            // 滑着的光标落在小数像素上，边上抗锯齿；两头圆的。
            let [left, top, right, bottom] = self.motion.caret_edges();
            let (x, y) = (page.x as f32, page.y as f32);
            let accent = cx.theme.palette.accent;
            painter.fill_rounded_edges(
                [x + left, y + top, x + right, y + bottom],
                (right - left) / 2.0,
                accent.with_alpha(accent.a * alpha),
            );
        }
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        self.handle(event, cx)
    }

    fn focusable(&self) -> bool {
        true
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let animation = self.motion.step(seconds);
        let Some(laid) = &self.laid else {
            return animation;
        };
        let [top, .., left] = self.margins_in(laid.form.scale());
        Animation {
            repaint: (animation.repaint).map(|caret| caret.translate(left, top)),
            ..animation
        }
    }

    fn pointer_shape(&self) -> PointerShape {
        self.motion.pointing.shape()
    }

    /// 输入法的候选框贴着光标最后停的地方，不跟着它滑。
    fn text_cursor(&self, bounds: Rect) -> Option<Rect> {
        let page = self.page(bounds, self.laid.as_ref()?.form.scale());
        self.caret_rect()
            .map(|caret| caret.translate(page.x, page.y))
    }

    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<Node> {
        let mut node = Node::new(Role::MultilineTextInput);
        node.add_action(Action::Focus);
        Some(node)
    }

    fn accessible_parts(&self, cx: &AccessCx<'_, S>) -> Vec<Node> {
        let Some(laid) = &self.laid else {
            return Vec::new();
        };
        let state = self.draft.state();
        let blocks = self.segments.iter().enumerate().map(|(index, segment)| {
            // 排好的照排的念（光标那块露着符号），没排的照文章。
            let laid = laid.sheet.piece(index).text().map(Cow::Borrowed);
            match segment {
                Segment::Block(block) => {
                    let block = &state.document.blocks()[*block];
                    (Some(block), laid.unwrap_or_else(|| block.shown_text()))
                }
                Segment::Line(range) | Segment::Html { lines: range, .. } => {
                    let source = &state.edit.text()[range.clone()];
                    (None, laid.unwrap_or(Cow::Borrowed(source)))
                }
            }
        });
        let page = self.page(cx.bounds(), laid.form.scale());
        laid.sheet.parts((page.x, page.y), blocks)
    }
}

crate::into_element!(generic MarkdownEditor);

#[cfg(test)]
impl<S: 'static> MarkdownEditor<S> {
    pub(super) fn laid_blocks(&self) -> usize {
        self.laid.as_ref().map_or(0, |laid| laid.sheet.laid())
    }

    pub(crate) fn probe(&self) -> super::MotionProbe {
        self.motion.probe()
    }
}
