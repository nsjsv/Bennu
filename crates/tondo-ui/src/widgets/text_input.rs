//! 输入框：单行（`text_input`）和多行（`text_area`）。打字、输入法、选中（拖、Shift 加方向键、Shift 加点、
//! 双击选词、三击全选或选一行，接着拖按词、按行扩，选好的进主选区）、中键粘贴主选区、撤销重做、按词挪删；
//! 显示的永远是应用里的值。光标、选中、横着滚、长高怎么动见 `text_input_motion.rs`。

use std::ops::Range;
use std::rc::Rc;

use tondo::accesskit::{Action, Node, Role};
use tondo::{ImeInput, Key, Painter, PointerButton, PointerShape, Rect, TextEdit, TransferKinds};

use super::edit_menu::{EditCommand, EditMenu, Editing};
use super::icon::{draw_icon, Icon};
use super::press::{Clicks, Stretch};
use super::scroller::Scroller;
use crate::glow::Spot;
use crate::theme::Theme;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{
    newer, AccessCx, Animation, Change, Children, Event, EventCx, LayoutCx, PaintCx, Status, Widget,
};
pub use builder::{folded_input, password_input, text_area, text_input};
use motion::Motion;
use shape::{Lines, Shaped};

/// 单行框多高（逻辑像素）。确定按钮从框尾巴上扯下来时，连着的那块也这么高（[`super::split_button`]）。
pub(crate) const HEIGHT: f32 = 40.0;
const RING: f32 = 2.0;
const CARET: f32 = 2.0;
/// 回车交了时框上盖一层强调色，最亮时多浓。
const FLASH: f32 = 0.3;
const ICON: f32 = 18.0;
const ICON_GAP: f32 = 10.0;
/// 清空的叉画多大、能点的那块（方的）多大、离框的右边多远。
const CLEAR: f32 = 14.0;
const CLEAR_SIDE: f32 = 28.0;
const CLEAR_INSET: f32 = 6.0;
type ChangeAction<S> = Rc<dyn Fn(&mut S, String)>;
type SubmitAction<S> = Rc<dyn Fn(&mut S)>;
type FocusAction<S> = Rc<dyn Fn(&mut S, bool)>;

/// 字照原样画，还是每个字画成一个点（密码）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    Plain,
    Masked,
}

pub struct TextInput<S: 'static> {
    value: String,
    placeholder: String,
    invalid: bool,
    /// 字前面的图标（搜索框的放大镜）。
    icon: Option<Icon>,
    /// 有字时最右边出一个叉，点了清空；这是读屏软件念的名字。
    clear: Option<String>,
    over_clear: bool,
    lines: Lines,
    shown: Shown,
    on_change: Option<ChangeAction<S>>,
    on_submit: Option<SubmitAction<S>>,
    on_cancel: Option<SubmitAction<S>>,
    /// 光标已经在最后、没选着字时按 → 或 End（收下接在后面的建议）。
    on_past_end: Option<SubmitAction<S>>,
    /// 框已经空着时按退格（删掉接在前面的标签）。
    on_backspace_when_empty: Option<SubmitAction<S>>,
    /// 拿到焦点时选中哪一段（字节）。
    select_on_focus: Option<Range<usize>>,
    /// 应用要过几次「全选上」。
    select_all_requests: u64,
    /// 描述里说该不该有焦点；`None` 是不管，由点击、Tab 定。
    wants_focus: Option<bool>,
    /// 一出现就拿焦点，之后不管（HTML 的 autofocus）。
    autofocus: bool,
    on_focus: Option<FocusAction<S>>,
    has_focus: bool,
    frame: Frame,
    edit: TextEdit,
    shaped: Option<Shaped>,
    clicks: Clicks,
    /// 按下时选的（双击的词、三击的行）：拖着从它往外扩。
    stretch: Stretch,
    dragging: bool,
    /// 连着按上下键时想停在的横坐标：经过短的行再回到长的行，还在原来那一列。
    column: Option<f32>,
    motion: Motion,
    /// 多行框的字比框高时在框里滚。
    scroller: Scroller,
    /// 上次排版定下的高（对齐到整像素之前）：单行的字按它竖着居中。
    height: f32,
    /// 右键的剪切、复制、粘贴、全选。
    menu: EditMenu,
}

impl<S: 'static> Widget<S> for TextInput<S> {
    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<Node> {
        let mut node = Node::new(match (self.lines, self.shown) {
            (Lines::Single, Shown::Masked) => Role::PasswordInput,
            (Lines::Single, Shown::Plain) | (Lines::Folded { .. }, _) => Role::TextInput,
            (Lines::Multi { .. }, _) => Role::MultilineTextInput,
        });
        // 读屏软件那边密码也只给点。
        node.set_value(self.shown_text().text);
        if !self.placeholder.is_empty() {
            node.set_placeholder(self.placeholder.as_str());
        }
        node.add_action(Action::Focus);
        Some(node)
    }

    fn accessible_parts(&self, cx: &AccessCx<'_, S>) -> Vec<Node> {
        self.clear_node(cx.bounds(), cx.scale())
            .into_iter()
            .collect()
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: TextInput<S> = newer(newer_widget);
        let mut change =
            Change::layout_if(&(self.frame, self.lines), &(incoming.frame, incoming.lines));
        // 应用里的值和框里的不一样（应用在别处改了，或者没接受刚打的字）：照应用的来，排版时重排。排好的那份
        // 留到那时，这之间输入法问光标在哪还答得上（答屏幕上的那个）。
        if incoming.value != self.edit.text() {
            self.edit.set_text(incoming.value.clone());
            change |= Change::LAYOUT | Change::PAINT;
        }
        if self.select_all_requests != incoming.select_all_requests {
            self.select_all_requests = incoming.select_all_requests;
            self.edit.select_all();
            change |= Change::PAINT;
        }
        if self.placeholder != incoming.placeholder {
            change |= Change::LAYOUT | Change::PAINT;
        }
        change |= Change::paint_if(&self.icon, &incoming.icon);
        change |= Change::layout_if(&self.clear, &incoming.clear);
        self.clear = incoming.clear;
        if self.invalid != incoming.invalid {
            self.motion.set_invalid(incoming.invalid);
            change |= Change::ANIMATE;
        }
        match incoming.wants_focus {
            Some(true) if !self.has_focus => change |= Change::FOCUS,
            Some(false) if self.has_focus => change |= Change::BLUR,
            _ => {}
        }
        self.wants_focus = incoming.wants_focus;
        self.on_focus = incoming.on_focus;
        self.value = incoming.value;
        self.placeholder = incoming.placeholder;
        self.invalid = incoming.invalid;
        self.icon = incoming.icon;
        self.lines = incoming.lines;
        self.shown = incoming.shown;
        self.on_change = incoming.on_change;
        self.on_submit = incoming.on_submit;
        self.on_cancel = incoming.on_cancel;
        self.on_past_end = incoming.on_past_end;
        self.on_backspace_when_empty = incoming.on_backspace_when_empty;
        self.select_on_focus = incoming.select_on_focus;
        self.frame = incoming.frame;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let menu = self
            .menu
            .panel(Editing::Editable, self.edit.selection().is_some());
        Children::New(menu.into_iter().collect())
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        self.menu.sync_labels(cx);
        cx.set_float(
            self.menu
                .panel(Editing::Editable, self.edit.selection().is_some()),
        );
        let scale = cx.scale();
        let size = cx.font_px(cx.theme().text.body);
        // 折着行的先按最宽的折，再照折好的字定多宽；别的先有宽度，再排字。
        let given = match self.lines {
            Lines::Folded { most, .. } => cx.px(most).min(constraints.max.width),
            Lines::Single | Lines::Multi { .. } => {
                let usual = Extent::new(cx.px(200.0), 0.0);
                constraints.fit(self.frame, usual, scale).width
            }
        };
        let room = self.inner(Rect::new(0, 0, given as i32, 0), scale).width as f32;
        let wrap = match self.lines {
            Lines::Single => None,
            Lines::Folded { .. } => Some(room - cx.px(CARET)),
            Lines::Multi { .. } => Some(room),
        };
        let shown = self.shown_text();
        let stale = self.shaped.as_ref().is_none_or(|shaped| {
            (shaped.size, shaped.wrap) != (size, wrap)
                || shaped.text.text() != shown.text
                || shaped.placeholder.text() != self.placeholder
        });
        if stale {
            let text = cx.text();
            let paragraph = self.lines.shape(text, &shown.text, size, wrap);
            let placeholder = self.lines.shape(text, &self.placeholder, size, wrap);
            self.shaped = Some(Shaped {
                size,
                scale,
                wrap,
                empty: shown.text.is_empty(),
                text: paragraph,
                placeholder,
                cursor: 0,
                preedit: None,
                selection: None,
                room,
                caret_width: cx.px(CARET),
            });
            self.motion.retyped();
            self.retarget(shown);
            cx.animate();
        }
        // 单行变宽变窄时字不用重排，只是露得出的一截变了：照新的宽度重定往左挪多少。
        if let Some(shaped) = self.shaped.as_mut().filter(|shaped| shaped.room != room) {
            shaped.room = room;
            self.retarget(self.shown_text());
        }
        let width = match self.lines {
            Lines::Folded { .. } => self.folded_width(scale),
            Lines::Single | Lines::Multi { .. } => given,
        };
        let extent = constraints.fit(self.frame, Extent::new(width, self.motion.height()), scale);
        self.height = extent.height;
        self.fit_rows();
        self.place_bar(extent.width, extent.height);
        extent
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let Some(shaped) = &self.shaped else {
            return;
        };
        let (bounds, palette, motion) = (cx.bounds, &cx.theme.palette, &self.motion);
        let radius = cx.px(cx.theme.radius.control);
        // 焦点圈和警示圈是同一圈：标着警示时没焦点也在、是警示色，两样都淡入淡出。
        let ring_color = palette.accent.mix(palette.danger, motion.invalid());
        let ring_alpha = 1.0 - (1.0 - motion.focus()) * (1.0 - motion.invalid());
        if ring_alpha > 0.0 {
            let ring = cx.px(RING).round();
            painter.stroke_rounded_rect(
                bounds.inset(-(ring as i32)),
                radius + ring,
                ring,
                ring_color.with_alpha(ring_alpha),
            );
        }
        // 窗口的悬停底包着它时自己不再变亮。
        let hover = match cx.glow_covers_hover() {
            true => 0.0,
            false => motion.hover(),
        };
        painter.fill_rounded_rect(
            bounds,
            radius,
            palette.state_layer(0.03 * hover).laid_on(palette.high),
        );
        let flash = motion.flash_alpha();
        if flash > 0.0 {
            painter.fill_rounded_rect(bounds, radius, palette.accent.with_alpha(FLASH * flash));
        }
        if let Some(icon) = &self.icon {
            let side = cx.px(ICON).round() as i32;
            let top = match self.lines {
                Lines::Single => bounds.y + (bounds.height - side) / 2,
                Lines::Folded { .. } | Lines::Multi { .. } => {
                    bounds.y + cx.px(self.lines.padding().1).round() as i32
                }
            };
            draw_icon(
                painter,
                icon,
                Rect::new(
                    bounds.x + cx.px(self.lines.padding().0).round() as i32,
                    top,
                    side,
                    side,
                ),
                palette.muted,
            );
        }
        if let Some(area) = self.clear_area(bounds, cx.scale) {
            let tone = match self.over_clear {
                true => palette.text,
                false => palette.muted,
            };
            let spare = (area.width - cx.px(CLEAR).round() as i32) / 2;
            draw_icon(painter, &Icon::Close, area.inset(spare), tone);
        }
        if let Some((thumb, color)) = self.scroller.drawn_thumb(palette) {
            let thumb = thumb.translate(bounds.x, bounds.y);
            painter.fill_rounded_rect(thumb, thumb.width as f32 / 2.0, color);
        }
        let inner = self.inner(bounds, cx.scale);
        // 上下不在留白那里切齐：滚着的多行框，字一直露到框的上下边；单行的字可能伸出那一行（阿拉伯字母下面的点）。
        // 折着行的留白窄，会露出上一行、下一行的边，只让出字伸出去的那一点。
        let (top, bottom) = match self.lines {
            Lines::Single | Lines::Multi { .. } => (bounds.y, bounds.bottom()),
            Lines::Folded { .. } => {
                let overhang = shaped.text.overhang().ceil() as i32;
                (inner.y - overhang, inner.bottom() + overhang)
            }
        };
        // 光标在最右边时有两个像素宽，裁的时候给它留出来。
        let mut inside = painter.clipped(Rect::from_edges(
            inner.x,
            top,
            inner.right() + cx.px(CARET).round() as i32,
            bottom,
        ));
        let (x, y) = self.text_origin(bounds, shaped, motion.scroll());
        let placeholder = motion.placeholder();
        if placeholder > 0.0 {
            let color = palette.faint.with_alpha(palette.faint.a * placeholder);
            shaped
                .placeholder
                .draw(&mut inside, cx.text, (inner.x, y), color);
        }
        if !shaped.empty {
            // 选中的底色只在有焦点时画，跟着焦点淡入淡出。
            if let Some(range) = shaped.selection.clone() {
                let color = palette
                    .selection
                    .with_alpha(palette.selection.a * motion.focus());
                let (x, y) = (x as f32, y as f32);
                let rows = motion.selection_edges().rows_of(&shaped.text, range);
                for [left, top, right, bottom] in rows {
                    inside.fill_rounded_edges(
                        [x + left, y + top, x + right, y + bottom],
                        0.0,
                        color,
                    );
                }
            }
            motion.draw_text(&shaped.text, &mut inside, cx.text, (x, y), palette.text);
        }
        if let Some(range) = shaped.preedit.clone() {
            // 正在拼的字下面一道细线，和已经上屏的分开。
            let thickness = cx.px(1.5).round().max(1.0) as i32;
            for span in shaped.text.spans(range) {
                let line = span.translate(x, y);
                let baseline = line.bottom() - cx.px(4.0).round() as i32;
                inside.fill_rect(
                    Rect::new(line.x, baseline, line.width, thickness),
                    palette.text,
                );
            }
        }
        let caret_alpha = motion.caret_alpha();
        if caret_alpha > 0.0 && shaped.selection.is_none() {
            // 滑着的光标落在小数像素上，边上抗锯齿；两头圆的。
            let [left, top, right, bottom] = motion.caret_edges(self.caret_box(shaped));
            let (x, y) = (bounds.x as f32, bounds.y as f32);
            inside.fill_rounded_edges(
                [x + left, y + top, x + right, y + bottom],
                (right - left) / 2.0,
                ring_color.with_alpha(caret_alpha),
            );
        }
    }

    fn reach(&self) -> f32 {
        RING
    }

    /// 拿着焦点时已经有一圈焦点圈，不再套一圈。
    fn hover_spot(&self, bounds: Rect, scale: f32, theme: &Theme) -> Option<Spot> {
        self.on_change
            .as_ref()
            .filter(|_| !self.has_focus)
            .map(|_| Spot::wrapping(bounds, theme.radius.control * scale, scale))
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        if self.menu.open_on(event, cx) {
            cx.request_focus();
            return Status::Handled;
        }
        if self.menu.close_on(event, cx) {
            return Status::Handled;
        }
        if let Some(command) = EditCommand::of(event) {
            self.edit_command(command, cx);
            return Status::Handled;
        }
        if self.clear_on(event, cx) || self.scroll_event(event, cx) == Status::Handled {
            return Status::Handled;
        }
        match event {
            Event::PointerPressed {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                cx.request_focus();
                // 正在拼字时不挪光标，免得拼了一半的字跑到别处。
                if let (Some(byte), None) = (self.hit(cx.bounds(), *x, *y), self.edit.preedit()) {
                    let shaped = self.shaped.as_ref().expect("能点到就排过");
                    let clicks = self.clicks.press(cx, *x, *y);
                    let anchor = self.to_shown(self.edit.anchor());
                    let all = self.selects_all(clicks);
                    // 按着 Shift 单击：从选中的那头（没选中是光标）扩到这里。单行里三击（密码框双击）是全选。
                    self.stretch = match (cx.modifiers().shift, clicks, all) {
                        (true, 1, _) => Stretch::press(1, anchor, &shaped.text),
                        (_, _, true) => Stretch::press(1, 0, &shaped.text),
                        _ => Stretch::press(clicks, byte, &shaped.text),
                    };
                    let (anchor, cursor) = match (clicks, all) {
                        (1, _) => self.stretch.to(byte, &shaped.text),
                        (_, true) => (0, shaped.text.text().len()),
                        _ => {
                            let range = self.stretch.origin();
                            (range.start, range.end)
                        }
                    };
                    self.select_shown(anchor, cursor);
                    self.dragging = true;
                    self.column = None;
                    cx.capture_pointer();
                    self.edited(cx);
                }
                Status::Handled
            }
            Event::PointerMoved { x, y } if self.dragging => {
                if let (Some(byte), Some(shaped)) = (self.hit(cx.bounds(), *x, *y), &self.shaped) {
                    let (anchor, cursor) = self.stretch.to(byte, &shaped.text);
                    self.select_shown(anchor, cursor);
                    self.edited(cx);
                    // 拖到了框外面才跟：在里面拖时字从指针底下滑走，会多选。
                    if !cx.visible().contains(*x, *y) {
                        self.reveal_caret(cx);
                    }
                }
                Status::Handled
            }
            Event::PointerReleased { .. } if self.dragging => {
                self.dragging = false;
                self.offer_primary(cx);
                Status::Handled
            }
            // 中键粘贴主选区：先把光标放到点的地方（正在拼字时不挪）。
            Event::PointerPressed {
                x,
                y,
                button: PointerButton::Middle,
            } => {
                cx.request_focus();
                if let (Some(byte), None) = (self.hit(cx.bounds(), *x, *y), self.edit.preedit()) {
                    self.select_shown(byte, byte);
                    self.column = None;
                    self.edited(cx);
                }
                cx.paste_primary(TransferKinds::TEXT_AND_FILES);
                Status::Handled
            }
            Event::Key(input) if input.key == Key::Escape => {
                if let Some(cancel) = self.on_cancel.clone() {
                    cx.update(|app| cancel(app));
                }
                cx.release_focus();
                Status::Handled
            }
            Event::PressedElsewhere => {
                cx.release_focus();
                Status::Handled
            }
            // 换不了行的 Ctrl+回车留给外面（填完了、提交）。
            Event::Key(input)
                if input.key == Key::Enter
                    && input.modifiers.ctrl
                    && matches!(self.lines, Lines::Multi { .. }) =>
            {
                Status::Ignored
            }
            Event::Key(input) if input.key == Key::Enter => {
                match (self.lines, self.on_submit.clone()) {
                    (Lines::Multi { .. }, _) => {
                        self.edit.insert("\n");
                        self.column = None;
                        self.edited(cx);
                        self.reveal_caret(cx);
                        Status::Handled
                    }
                    (Lines::Single | Lines::Folded { .. }, Some(submit)) => {
                        self.motion.flash();
                        cx.update(|app| submit(app));
                        Status::Handled
                    }
                    (Lines::Single | Lines::Folded { .. }, None) => Status::Ignored,
                }
            }
            Event::Key(input) if clipboard_key(input).is_some() => {
                let command = match clipboard_key(input) {
                    Some('x') => EditCommand::Cut,
                    Some('c') => EditCommand::Copy,
                    _ => EditCommand::Paste,
                };
                self.edit_command(command, cx);
                Status::Handled
            }
            Event::Pasted(transfer) => {
                self.insert_transfer(transfer);
                self.edited(cx);
                self.reveal_caret(cx);
                Status::Handled
            }
            Event::DragOver { offered, .. } if TransferKinds::TEXT_AND_FILES.any_of(*offered) => {
                cx.accept_drop(TransferKinds::TEXT_AND_FILES);
                Status::Handled
            }
            Event::Drop { x, y, transfer, .. } => {
                if let Some(byte) = self.hit(cx.bounds(), *x, *y) {
                    self.select_shown(byte, byte);
                }
                // 没收成的没有东西可插。
                if let Ok(transfer) = transfer {
                    self.insert_transfer(transfer);
                }
                cx.request_focus();
                self.edited(cx);
                self.reveal_caret(cx);
                Status::Handled
            }
            Event::Key(input) if self.past_end(input) => {
                let action = self.on_past_end.clone().expect("有动作才算");
                cx.update(|app| action(app));
                Status::Handled
            }
            Event::Key(input)
                if input.key == Key::Backspace
                    && self.edit.text().is_empty()
                    && self.edit.preedit().is_none() =>
            {
                if let Some(action) = self.on_backspace_when_empty.clone() {
                    cx.update(|app| action(app));
                }
                Status::Handled
            }
            Event::Key(input) => {
                if !matches!(input.key, Key::Up | Key::Down | Key::PageUp | Key::PageDown) {
                    self.column = None;
                }
                let used = self.move_by_line(input) || self.edit.key(input);
                if !used {
                    return Status::Ignored;
                }
                // Shift 加方向键选的，每按一下选好一次。
                if input.modifiers.shift {
                    self.offer_primary(cx);
                }
                self.edited(cx);
                self.reveal_caret(cx);
                Status::Handled
            }
            Event::Ime(input) => {
                let composing = self.edit.preedit().is_some();
                self.edit.ime(input.clone());
                self.edited(cx);
                // 没在拼字时送来的空拼写什么都没改，输入法激活时会来一份：不把滚开的页面拉回光标。
                let nothing = matches!(input, ImeInput::Preedit(_))
                    && !composing
                    && self.edit.preedit().is_none();
                if !nothing {
                    self.reveal_caret(cx);
                }
                Status::Handled
            }
            Event::Hovered(inside) => {
                self.motion.set_hover(*inside);
                Status::Ignored
            }
            Event::Wake if self.has_focus => {
                self.motion.breathe();
                Status::Handled
            }
            Event::Focused(focused) => {
                self.has_focus = *focused;
                if let (true, Some(range)) = (*focused, self.select_on_focus.clone()) {
                    self.edit.select(range);
                    // 点进来的：手抖一下不算拖选，选好的一段不动。
                    self.dragging = false;
                    self.edited(cx);
                }
                self.motion.set_focus(*focused);
                self.motion
                    .show_caret(*focused && cx.window_state().active, cx.caret_blink());
                // 选中的底色只在有焦点时画。
                cx.invalidate(Change::PAINT);
                if let (Some(action), true) =
                    (self.on_focus.clone(), self.wants_focus != Some(*focused))
                {
                    let focused = *focused;
                    cx.update(|app| action(app, focused));
                }
                Status::Ignored
            }
            Event::WindowActive(active) => {
                self.motion.show_caret(*active, cx.caret_blink());
                cx.invalidate(Change::ANIMATE);
                Status::Ignored
            }
            _ => Status::Ignored,
        }
    }

    fn wants_focus(&self) -> bool {
        self.wants_focus == Some(true) || self.autofocus
    }

    fn focusable(&self) -> bool {
        true
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let caret = self.shaped.as_ref().map(|shaped| self.caret_box(shaped));
        let before = self.motion.height();
        let mut animation = self.motion.step(seconds, caret);
        // 框还在长高：外面的滚动区一帧帧才滚得到光标。
        if self.has_focus && self.motion.height() != before {
            animation.change |= Change::REVEAL;
        }
        self.step_scroll(seconds, &mut animation);
        animation
    }

    fn reveal_area(&self, bounds: Rect) -> Option<Rect> {
        self.caret(bounds)
    }

    fn pointer_shape(&self) -> PointerShape {
        match (self.over_clear, self.scroller.gutter_hovered()) {
            (true, _) => PointerShape::Pointer,
            (false, true) => PointerShape::Default,
            (false, false) => PointerShape::Text,
        }
    }

    fn text_cursor(&self, bounds: Rect) -> Option<Rect> {
        self.caret(bounds)
    }
}

crate::into_element!(generic TextInput);

#[path = "text_input_builder.rs"]
mod builder;
#[path = "text_input_clear.rs"]
mod clear;
#[path = "text_input_edit.rs"]
mod edit;
pub(crate) use edit::clipboard_key;
#[path = "text_input_motion.rs"]
mod motion;
#[path = "text_input_scroll.rs"]
mod scroll;
#[path = "text_input_shape.rs"]
mod shape;
pub(crate) use shape::FOLDED_PADDING;
#[path = "text_input_typing.rs"]
mod typing;

#[cfg(test)]
pub(crate) use {motion::Probe, typing::TypingProbe};

#[cfg(test)]
impl<S: 'static> TextInput<S> {
    pub(crate) fn probe(&self) -> Probe {
        self.motion.probe()
    }
}
