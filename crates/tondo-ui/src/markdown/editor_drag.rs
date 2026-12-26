//! 编辑器里按着指针做的：点、拖着选（双击按词、三击按块接着扩），拖到上下边自动滚；按在选中的字上拖着挪——那几个字
//! 浮起来跟着指针，落点处光标滑着跟，放下时整段搬过去（一步撤销），字从原来的地方飞到新地方、原处合拢；拖出窗口就
//! 交给拖放（交出原文），拖回来照样是挪。别处拖进来的放在落点。

use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use tondo::{Canvas, DragImage, Rect, Transfer};

use super::editor::{places, MarkdownEditor};
use super::editor_pieces::Shift;
use super::sheet::Keepsake;
use crate::widget::{Change, EventCx};
use crate::widgets::press::Stretch;
use crate::widgets::scroller::edge_speed;

/// 按下以后挪了这么远（逻辑像素）才算拖开：手抖不算。
const DRAG_THRESHOLD: f64 = 6.0;
/// 浮着跟指针走的字多浓。
pub(super) const FLOATING: f32 = 0.6;

/// 按着指针在做什么。
pub(super) enum Held {
    /// 拖着选。
    Selecting,
    /// 按在链接上，还没拖开：松开就打开它。
    OnLink { to: Arc<str>, from: (f64, f64) },
    /// 按在选中的字上，还没拖开：松开就是点了一下，光标放到 `at`。
    Pressed { at: usize, from: (f64, f64) },
    /// 拖着选中的字挪。
    Carrying(Carry),
}

pub(super) struct Carry {
    range: Range<usize>,
    /// 那几个字照排好的样子另存的，和段落左上角离指针多远（物理像素）。
    kept: Vec<(Keepsake, (f32, f32))>,
}

impl<S: 'static> MarkdownEditor<S> {
    pub(super) fn press(&mut self, cx: &mut EventCx<'_, S>, x: f64, y: f64) {
        cx.request_focus();
        // 正在拼字时不挪光标，免得拼了一半的字跑到别处。
        if self.composing() {
            return;
        }
        let (clicks, modifiers) = (self.clicks.press(cx, x, y), cx.modifiers());
        let link = match clicks == 1 && !modifiers.shift {
            true => self.link_under(cx.bounds(), (x, y), modifiers.ctrl),
            false => None,
        };
        match (link, self.hit(cx.bounds(), x, y)) {
            (Some((to, _)), Some(at)) => {
                self.pressed = at;
                self.pointer = (x, y);
                self.held = Some(Held::OnLink { to, from: (x, y) });
                cx.capture_pointer();
            }
            (None, Some(at)) => self.press_words(cx, (x, y), at, clicks),
            (_, None) => {}
        }
    }

    /// 按在字上，是接连的第 `clicks` 下：离得最近的是原文 `at`。
    fn press_words(&mut self, cx: &mut EventCx<'_, S>, (x, y): (f64, f64), at: usize, clicks: u8) {
        self.pointer = (x, y);
        self.exported = None;
        cx.capture_pointer();
        let on_selection =
            (self.draft.state().edit.selection()).is_some_and(|range| range.contains(&at));
        let extend = cx.modifiers().shift && clicks == 1;
        if on_selection && clicks == 1 && !extend {
            self.held = Some(Held::Pressed { at, from: (x, y) });
            return;
        }
        let at = match clicks {
            1 => at,
            _ => self.pressed,
        };
        self.pressed = at;
        // 先把光标放过去：点的那块换成原文，按词、按行选和接着拖都照换好的样子。按着 Shift 单击是从原来那头扩过来，
        // 光标先不动。
        if !extend {
            self.draft.state_mut().edit.place_cursor(at);
            self.refresh(cx.text());
        }
        let Some(laid) = &self.laid else {
            return;
        };
        let (anchor, cursor) = {
            let state = self.draft.state();
            let places = places(&self.segments, self.shown, &state, laid);
            self.stretch = match extend {
                true => Stretch::press(1, state.edit.anchor(), &places),
                false => Stretch::press(clicks, at, &places),
            };
            match clicks {
                1 => self.stretch.to(at, &places),
                _ => {
                    let origin = self.stretch.origin();
                    (origin.start, origin.end)
                }
            }
        };
        self.draft.state_mut().edit.select_between(anchor, cursor);
        self.held = Some(Held::Selecting);
        self.column = None;
        self.changed(cx);
    }

    /// 按着指针挪了：接着选、拖开选中的字、拖着的字跟上；到了上下边开始自动滚。
    pub(super) fn pointer_moved(&mut self, cx: &mut EventCx<'_, S>, x: f64, y: f64) {
        self.pointer = (x, y);
        // 先看要不要自动滚：滚着的时候光标不重新开始呼吸（呼吸的定时会把每帧要的那个挤掉）。
        let selecting = matches!(self.held, Some(Held::Selecting | Held::Carrying(_)));
        if selecting && scroll_speed(cx, y) != 0.0 && self.scrolled_at.is_none() {
            self.scrolled_at = Some(cx.now());
            self.motion.hold_breath();
            cx.wake_after(Duration::ZERO);
        }
        match &self.held {
            Some(Held::Selecting) => self.select_to_pointer(cx),
            Some(Held::OnLink { from, .. } | Held::Pressed { from, .. })
                if within_threshold(cx, *from, (x, y)) => {}
            Some(Held::OnLink { from, .. }) => {
                // 拖开了：和按在普通的字上一样接着选、挪。
                let from = *from;
                self.held = None;
                self.press_words(cx, from, self.pressed, 1);
                self.pointer_moved(cx, x, y);
            }
            Some(Held::Pressed { from, .. }) => {
                let from = *from;
                self.lift(cx, from);
            }
            Some(Held::Carrying(_)) if !cx.window().contains(x, y) => self.export(cx),
            Some(Held::Carrying(_)) => self.aim_drop(cx, Some((x, y))),
            None => {}
        }
    }

    /// 自动滚的一帧（每帧要一次 [`crate::widget::Event::Wake`]）：按过去的时间滚一段，选中、落点跟着指针。返回滚了没有。
    pub(super) fn edge_scroll(&mut self, cx: &mut EventCx<'_, S>) -> bool {
        let Some(last) = self.scrolled_at else {
            return false;
        };
        let speed = scroll_speed(cx, self.pointer.1);
        if speed == 0.0 || self.held.is_none() {
            self.scrolled_at = None;
            return false;
        }
        let seconds = cx.now().saturating_duration_since(last).as_secs_f64();
        cx.scroll_by(speed * seconds);
        self.scrolled_at = Some(cx.now());
        cx.wake_after(Duration::ZERO);
        match &self.held {
            Some(Held::Selecting) => self.select_to_pointer(cx),
            Some(Held::Carrying(_)) => self.aim_drop(cx, Some(self.pointer)),
            _ => {}
        }
        true
    }

    fn select_to_pointer(&mut self, cx: &mut EventCx<'_, S>) {
        let (x, y) = self.pointer;
        let (Some(at), Some(laid)) = (self.hit(cx.bounds(), x, y), &self.laid) else {
            return;
        };
        let (anchor, cursor) = {
            let state = self.draft.state();
            self.stretch
                .to(at, &places(&self.segments, self.shown, &state, laid))
        };
        self.draft.state_mut().edit.select_between(anchor, cursor);
        self.changed(cx);
    }

    /// 拖开了：选中的那几个字照排好的样子另存一份，浮起来跟着指针（按下时 `from`）。
    fn lift(&mut self, cx: &mut EventCx<'_, S>, from: (f64, f64)) {
        let (Some(laid), Some(range)) = (&self.laid, self.draft.state().edit.selection()) else {
            self.held = None;
            return;
        };
        let page = self.page(cx.bounds(), cx.scale());
        let kept = {
            let state = self.draft.state();
            let places = places(&self.segments, self.shown, &state, laid);
            let (start, end) = (places.spot(range.start), places.spot(range.end));
            (start.block..=end.block)
                .filter_map(|block| {
                    let piece = laid.sheet.piece(block);
                    let low = if block == start.block { start.at } else { 0 };
                    let high = if block == end.block {
                        end.at
                    } else {
                        usize::MAX
                    };
                    let kept = piece.keep(|byte| (low..high).contains(&byte))?;
                    let ((x, y), _) = piece.glyphs()?;
                    let offset = (
                        page.x as f32 + x - from.0 as f32,
                        page.y as f32 + piece.top() + y - from.1 as f32,
                    );
                    (!kept.is_empty()).then_some((kept, offset))
                })
                .collect()
        };
        self.held = Some(Held::Carrying(Carry { range, kept }));
        self.aim_drop(cx, Some(self.pointer));
    }

    /// 落点跟到指针 `at`（窗口坐标；`None` 是拖走了，没有落点）：光标滑过去。
    pub(super) fn aim_drop(&mut self, cx: &mut EventCx<'_, S>, at: Option<(f64, f64)>) {
        self.drop_at = at.and_then(|(x, y)| self.hit(cx.bounds(), x, y));
        self.aim();
        cx.invalidate(Change::PAINT | Change::ANIMATE);
    }

    /// 松开了：选好了交给主选区；点在选中的字上没拖开就是放光标；拖着的字放下。
    pub(super) fn release(&mut self, cx: &mut EventCx<'_, S>) {
        self.scrolled_at = None;
        match self.held.take() {
            Some(Held::Selecting) => {
                // 分段、照原文显示的那块跟上光标。
                self.changed(cx);
                cx.select_primary(&self.selected_text());
            }
            Some(Held::OnLink { to, .. }) => self.follow_link(&to, cx),
            Some(Held::Pressed { at, .. }) => {
                self.draft.state_mut().edit.place_cursor(at);
                self.changed(cx);
            }
            Some(Held::Carrying(carry)) => {
                if let Some(to) = self.drop_at.take() {
                    self.carry_to(carry.range, to);
                }
                self.changed(cx);
                cx.reveal_caret();
            }
            None => {}
        }
    }

    /// 原文 `range` 那段字挪到原来的第 `to` 个字节那里（一步撤销），挪过去的选上；放回自己身上什么都不做。
    pub(super) fn carry_to(&mut self, range: Range<usize>, to: usize) {
        if (range.start..=range.end).contains(&to) {
            return;
        }
        let mut state = self.draft.state_mut();
        let source = state.edit.text();
        let text = &source[range.clone()];
        let len = text.len();
        let (replaced, inserted, selected) = match to > range.end {
            true => (
                range.start..to,
                format!("{}{text}", &source[range.end..to]),
                to - len..to,
            ),
            false => (
                to..range.end,
                format!("{text}{}", &source[to..range.start]),
                to..to + len,
            ),
        };
        state.edit.replace(replaced, &inserted);
        state.edit.select_between(selected.start, selected.end);
        drop(state);
        self.moved = Some(Shift::Move { from: range, to });
    }

    /// 拖出了窗口：交给拖放，跟着指针的是那几个字；拖回来放下时还是挪（[`Self::dropped`]）。
    fn export(&mut self, cx: &mut EventCx<'_, S>) {
        let Some(Held::Carrying(carry)) = self.held.take() else {
            return;
        };
        self.scrolled_at = None;
        self.drop_at = None;
        let text = self.draft.state().edit.text()[carry.range.clone()].to_owned();
        let image = drag_image(&carry, cx);
        self.exported = Some(carry.range);
        match image {
            Some(image) => cx.start_drag_image(Transfer::Text(text), image),
            None => cx.start_drag(Transfer::Text(text)),
        }
        self.aim();
        cx.invalidate(Change::PAINT | Change::ANIMATE);
    }

    /// 拖着的东西放在了 `(x, y)`：是自己拖出去的那段原文就挪过来，别的插在落点。
    pub(super) fn dropped(&mut self, cx: &mut EventCx<'_, S>, x: f64, y: f64, dropped: &Transfer) {
        self.drop_at = None;
        let Some(at) = self.hit(cx.bounds(), x, y) else {
            return;
        };
        let Some(text) = self.written(dropped, at) else {
            return;
        };
        let exported = self.exported.take().filter(|range| {
            self.draft.state().edit.text().get(range.clone()) == Some(text.as_str())
        });
        match exported {
            Some(range) => self.carry_to(range, at),
            None => {
                let mut state = self.draft.state_mut();
                state.edit.place_cursor(at);
                state.edit.insert(&text);
            }
        }
        cx.request_focus();
        self.changed(cx);
    }

    /// 拖着挪的字这一帧画在哪（段落左上角，窗口坐标）。
    pub(super) fn floating(&self) -> Vec<(&Keepsake, (i32, i32))> {
        let Some(Held::Carrying(carry)) = &self.held else {
            return Vec::new();
        };
        let (x, y) = (self.pointer.0 as f32, self.pointer.1 as f32);
        carry
            .kept
            .iter()
            .map(|(kept, offset)| {
                let at = ((x + offset.0).round() as i32, (y + offset.1).round() as i32);
                (kept, at)
            })
            .collect()
    }

    /// 拖着选、拖着挪的时候分段、照原文显示的那块都不动。
    pub(super) fn holding(&self) -> bool {
        self.held.is_some()
    }
}

/// 从 `from` 挪到 `to`，还算手抖。
fn within_threshold<S>(cx: &EventCx<'_, S>, from: (f64, f64), to: (f64, f64)) -> bool {
    let reach = DRAG_THRESHOLD * f64::from(cx.scale());
    (to.0 - from.0).abs() <= reach && (to.1 - from.1).abs() <= reach
}

/// 指针在 `y` 时外面的滚动区每秒自动滚多少逻辑像素：只看被滚动区裁掉的那一边（编辑器在那边还有看不见的内容）。
/// 编辑器的上沿就在页面中间露着时，指针挨着它不往上滚：上面没有能选的了。
fn scroll_speed<S>(cx: &EventCx<'_, S>, y: f64) -> f64 {
    let (bounds, visible) = (cx.bounds(), cx.visible());
    let top = match visible.y > bounds.y {
        true => visible.y,
        false => i32::MIN / 2,
    };
    let bottom = match visible.bottom() < bounds.bottom() {
        true => visible.bottom(),
        false => i32::MAX / 2,
    };
    edge_speed((top, bottom), y, cx.scale())
}

/// 拖出窗口时跟着指针的图：那几个字照原样画在一张透明的画布上，按下的那一点对着指针。
fn drag_image<S>(carry: &Carry, cx: &mut EventCx<'_, S>) -> Option<DragImage> {
    let areas = carry.kept.iter().flat_map(|(kept, offset)| {
        let (x, y) = (offset.0.round() as i32, offset.1.round() as i32);
        kept.areas().map(move |area| area.translate(x, y))
    });
    let area = areas.reduce(|all, area| all.union(area))?;
    // 太大的图拖起来挡视线：只取按下那一点附近的一块。
    let limit = (400.0 * cx.scale()) as i32;
    let area = area.intersect(Rect::new(-limit / 2, -limit / 2, limit, limit));
    if area.is_empty() {
        return None;
    }
    let mut canvas = Canvas::new(area.width as u32, area.height as u32);
    let palette = cx.theme().palette;
    {
        let mut painter = canvas.painter(canvas.bounds());
        for (kept, offset) in &carry.kept {
            let at = (
                offset.0.round() as i32 - area.x,
                offset.1.round() as i32 - area.y,
            );
            kept.paint(&mut painter, cx.text(), &palette, at, 1.0);
        }
    }
    Some(DragImage {
        canvas,
        grip: (-area.x, -area.y),
    })
}
