//! Markdown 编辑器（[`super::markdown_editor`]）：照所见即所得的样子改一篇 [`Draft`]。光标所在那块照原文显示（符号淡、
//! 别的照格式），别的块显示渲染好的样子，块和块之间光标能停的空行单独显示（[`super::segments`]）。打字、删、撤销都在
//! 原文上做（[`tondo::TextEdit`]）；每改一次只重新解析、当场重排改到的那几块，存回去的原文只动了改到的字节。
//! 事件见 `editor_input.rs`，几个键在原文上做什么见 `editor_rules.rs`。

use std::ops::Range;
use std::rc::Rc;
use std::time::Instant;

use tondo::accesskit::{Action, Node, Role};
use tondo::{Painter, PointerShape, Rect, TextSystem};

use super::collect::line_start;
use super::draft::{Draft, DraftState};
use super::editor_drag::{Held, FLOATING};
use super::editor_motion::Motion;
use super::editor_pieces::{Laid, Shift};
use super::segments::{find, segments, Found, Places, Segment};
use super::sheet::{Form, Spot};
use crate::units::{fill, Constraints, Extent, Frame, Length};
use crate::widget::{
    access_rect, newer, AccessCx, Animation, Change, Children, Event, EventCx, LayoutCx, PaintCx,
    Status, Widget,
};
use crate::widgets::edit_menu::{EditMenu, Editing};
use crate::widgets::press::{Clicks, Stretch};

/// 光标多宽（逻辑像素）。
const CARET: f32 = 2.0;

type EditAction<S> = Rc<dyn Fn(&mut S)>;

pub struct MarkdownEditor<S: 'static> {
    pub(super) draft: Draft,
    pub(super) on_edit: Option<EditAction<S>>,
    pub(super) segments: Vec<Segment>,
    /// 分段时文章改到第几次、光标在哪一行的行首：都没变不用重新分段。
    segmented: Option<(u64, usize)>,
    /// 照原文显示的那一段：光标所在的块。拖着选的时候分段、这一块都停在按下时的样子，松开再换：不然块在指针底下
    /// 一会儿展开一会儿收起。
    pub(super) shown: Option<usize>,
    /// 按原文哪个位置露出符号（光标碰着的那些）：和分段一样，拖着的时候停在按下时那里。
    pub(super) reveal_at: usize,
    pub(super) laid: Option<Laid>,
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
        segments: Vec::new(),
        segmented: None,
        shown: None,
        reveal_at: 0,
        laid: None,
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
        let relaid = self.relay(text, shift.as_ref().zip(splice));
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

    /// 指针在 `(x, y)`（窗口坐标）时离它最近的原文位置。
    pub(super) fn hit(&self, bounds: Rect, x: f64, y: f64) -> Option<usize> {
        let laid = self.laid.as_ref()?;
        let state = self.draft.state();
        let spot = laid
            .sheet
            .hit(x as f32 - bounds.x as f32, y as f32 - bounds.y as f32);
        Some(places(&self.segments, self.shown, &state, laid).source(spot))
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
            return Change::NONE;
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
            height: Length::Hug,
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        self.menu.sync_labels(cx);
        let width = constraints.max.width;
        let form = Form::of(cx, width);
        if self.laid.as_ref().is_none_or(|laid| laid.form != form) {
            // 换了排法整篇重排：光标、选中、高直接到新地方，不从旧排法里飞过来。
            self.laid = Some(Laid::new(form));
            self.refresh(cx.text());
            self.motion.land();
        }
        cx.set_float(self.menu.panel(Editing::Editable, self.has_selection()));
        let height = self.motion.height();
        constraints.fit(
            Widget::<S>::frame(self),
            Extent::new(width, height.ceil()),
            cx.scale(),
        )
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let Some(laid) = &self.laid else {
            return;
        };
        let state = self.draft.state();
        let places = places(&self.segments, self.shown, &state, laid);
        let bounds = cx.bounds;
        let selection = state.edit.selection().filter(|_| self.has_focus);
        let rows = match &selection {
            Some(range) => self.motion.selection_rows(&laid.sheet.rows(
                places.spot(range.start),
                places.spot(range.end),
                &self.motion,
            )),
            None => Vec::new(),
        };
        let origin = (bounds.x, bounds.y);
        laid.sheet.paint(
            painter,
            cx,
            Rect::new(origin.0, origin.1, bounds.width, bounds.height),
            |_| Vec::new(),
            &rows,
            &self.motion,
        );
        self.motion
            .paint_ghosts(painter, cx.text, &cx.theme.palette, origin);
        if let Some(preedit) = state.edit.preedit() {
            // 正在拼的字下面一道细线，和已经上屏的分开。
            let start = places.spot(state.edit.cursor());
            let end = Spot {
                at: start.at + preedit.text.len(),
                ..start
            };
            let thickness = cx.px(1.5).round().max(1.0) as i32;
            for line in laid.sheet.rows(start, end, &self.motion) {
                let line = line.translate(bounds.x, bounds.y);
                let baseline = line.bottom() - cx.px(4.0).round() as i32;
                painter.fill_rect(
                    Rect::new(line.x, baseline, line.width, thickness),
                    cx.theme.palette.text,
                );
            }
        }
        for (glyphs, tones, at) in self.floating() {
            let colors: Vec<_> = (tones.iter())
                .map(|tone| {
                    let color = cx.theme.palette.tone(*tone);
                    color.with_alpha(color.a * FLOATING)
                })
                .collect();
            glyphs.draw(painter, cx.text, at, &colors);
        }
        // 拖着东西时落点的光标一直亮着（别处拖进来的时候编辑器还没焦点）。
        let (alpha, dropping) = match self.drop_at {
            Some(_) => (1.0, true),
            None => (self.motion.caret_alpha(), false),
        };
        if (selection.is_none() || dropping) && alpha > 0.0 {
            // 滑着的光标落在小数像素上，边上抗锯齿；两头圆的。
            let [left, top, right, bottom] = self.motion.caret_edges();
            let (x, y) = (bounds.x as f32, bounds.y as f32);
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
        self.motion.step(seconds)
    }

    fn pointer_shape(&self) -> PointerShape {
        PointerShape::Text
    }

    /// 输入法的候选框贴着光标最后停的地方，不跟着它滑。
    fn text_cursor(&self, bounds: Rect) -> Option<Rect> {
        self.caret_rect()
            .map(|caret| caret.translate(bounds.x, bounds.y))
    }

    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<Node> {
        let mut node = Node::new(Role::MultilineTextInput);
        node.add_action(Action::Focus);
        Some(node)
    }

    /// 每块一个节点：标题带级别。
    fn accessible_parts(&self, cx: &AccessCx<'_, S>) -> Vec<Node> {
        let Some(laid) = &self.laid else {
            return Vec::new();
        };
        let state = self.draft.state();
        let blocks = self.segments.iter().map(|segment| match segment {
            Segment::Block(block) => Some(&state.document.blocks()[*block]),
            Segment::Line(_) => None,
        });
        let bounds = cx.bounds();
        laid.sheet
            .parts(blocks)
            .into_iter()
            .map(|(role, text, rect, level)| {
                let mut node = Node::new(role);
                node.set_label(text);
                if let Some(level) = level {
                    node.set_level(level);
                }
                node.set_bounds(access_rect(rect.translate(bounds.x, bounds.y)));
                node
            })
            .collect()
    }
}

crate::into_element!(generic MarkdownEditor);

#[cfg(test)]
impl<S: 'static> MarkdownEditor<S> {
    pub(crate) fn probe(&self) -> super::MotionProbe {
        self.motion.probe()
    }
}
