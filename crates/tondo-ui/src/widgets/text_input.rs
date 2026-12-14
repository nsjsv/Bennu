//! 输入框：单行（`text_input`）和多行（`text_area`）。打字、输入法、选中（拖、Shift 加方向键、
//! 双击选词、三击全选或选一行，选好的进主选区）、中键粘贴主选区；显示的永远是应用里的值。

use std::rc::Rc;

use tondo::accesskit::{Action, Node, Role};
use tondo::{
    FontWeight, Key, KeyInput, Painter, Paragraph, PointerButton, PointerShape, Rect, Spring,
    SpringParams, TextEdit, Transfer, TransferKinds,
};

use super::edit_menu::{EditCommand, EditMenu, Editing};
use super::icon::{draw_icon, Icon};
use super::press::Clicks;
use crate::glow::Spot;
use crate::theme::Theme;
use crate::units::{fill, Constraints, Extent, Frame, Length};
use crate::widget::{
    newer, AccessCx, Animation, Change, Children, Event, EventCx, LayoutCx, PaintCx, Status, Widget,
};

const HEIGHT: f32 = 40.0;
/// 字离左右边多远（逻辑像素）；多行时离上下边多远。
const PADDING: f32 = 14.0;
const PADDING_Y: f32 = 10.0;
const RING: f32 = 2.0;
const CARET: f32 = 2.0;
const ICON: f32 = 18.0;
const ICON_GAP: f32 = 10.0;
/// 粘贴、拖进来时收文字和文件（文件按路径插进去），不收图片。
const TAKES: TransferKinds = TransferKinds {
    text: true,
    files: true,
    image: false,
};

type ChangeAction<S> = Rc<dyn Fn(&mut S, String)>;
type SubmitAction<S> = Rc<dyn Fn(&mut S)>;
type FocusAction<S> = Rc<dyn Fn(&mut S, bool)>;

/// 一行还是多行。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lines {
    /// 不折行，太长了横着挪；回车是提交。
    Single,
    /// 按宽度折行，至少 `rows` 行高，内容多了跟着长高；回车是换行。
    Multi { rows: u32 },
}

pub struct TextInput<S: 'static> {
    value: String,
    placeholder: String,
    invalid: bool,
    /// 字前面的图标（搜索框的放大镜）。
    icon: Option<Icon>,
    lines: Lines,
    on_change: Option<ChangeAction<S>>,
    on_submit: Option<SubmitAction<S>>,
    /// 描述里说该不该有焦点；`None` 是不管，由点击、Tab 定。
    wants_focus: Option<bool>,
    on_focus: Option<FocusAction<S>>,
    has_focus: bool,
    frame: Frame,
    edit: TextEdit,
    shaped: Option<Shaped>,
    clicks: Clicks,
    dragging: bool,
    /// 连着按上下键时想停在的横坐标：经过短的行再回到长的行，还在原来那一列。
    column: Option<f32>,
    hover: Spring,
    focus: Spring,
    painted: (u8, u8),
    /// 右键的剪切、复制、粘贴、全选。
    menu: EditMenu,
}

/// 排好的显示内容（文字中间插着正在拼的），以及排它们时的字号、缩放、折行宽度。
struct Shaped {
    size: f32,
    scale: f32,
    wrap: Option<f32>,
    text: Paragraph,
    placeholder: Paragraph,
    empty: bool,
    /// 光标、拼写、选中在显示内容里的字节位置。
    cursor: usize,
    preedit: Option<std::ops::Range<usize>>,
    selection: Option<std::ops::Range<usize>>,
    /// 单行太长时往左挪多少，光标总在看得见的地方。
    scroll: f32,
    /// 放字那一块多宽、光标多宽（物理像素）：只挪了光标时按它们重算 `scroll`。
    room: f32,
    caret_width: f32,
}

impl Shaped {
    /// 光标、选中、拼写换成 `shown` 里的；单行时让光标留在看得见的地方。
    fn follow(&mut self, shown: tondo::DisplayedText, single: bool) {
        self.cursor = shown.cursor;
        self.preedit = shown.preedit;
        self.selection = shown.selection;
        let caret = self.text.caret(self.cursor).x;
        if single {
            // 光标跑到右边外面就往左挪到刚好露出来，跑到左边外面就挪到刚好在最左。
            self.scroll = self
                .scroll
                .max(caret - self.room + self.caret_width)
                .min(caret)
                .max(0.0)
                .round();
        }
    }
}

/// 单行输入框。`value` 是应用里的值，改了通过 `on_change` 交回应用。
pub fn text_input<S: 'static>(value: impl Into<String>) -> TextInput<S> {
    field(value.into(), Lines::Single)
}

/// 多行输入框：按宽度折行，至少三行高，内容多了跟着长高（要限高就放进 `scroll`）。
pub fn text_area<S: 'static>(value: impl Into<String>) -> TextInput<S> {
    field(value.into(), Lines::Multi { rows: 3 })
}

fn field<S: 'static>(value: String, lines: Lines) -> TextInput<S> {
    let mut edit = TextEdit::default();
    edit.set_text(value.clone());
    TextInput {
        value,
        placeholder: String::new(),
        invalid: false,
        icon: None,
        lines,
        on_change: None,
        on_submit: None,
        wants_focus: None,
        on_focus: None,
        has_focus: false,
        frame: Frame {
            width: fill(),
            height: Length::Hug,
        },
        edit,
        shaped: None,
        clicks: Clicks::default(),
        dragging: false,
        column: None,
        hover: Spring::new(0.0, SpringParams::FADE),
        focus: Spring::new(0.0, SpringParams::FADE),
        painted: (0, 0),
        menu: EditMenu::default(),
    }
}

impl<S: 'static> TextInput<S> {
    /// 空着时显示的淡字。
    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// 字前面放一个图标。
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// 多行输入框至少几行高。
    pub fn rows(mut self, rows: u32) -> Self {
        if let Lines::Multi { .. } = self.lines {
            self.lines = Lines::Multi { rows: rows.max(1) };
        }
        self
    }

    /// 值不对（名字里有不能用的字）：框一直用警示色圈着。
    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }

    pub fn on_change(mut self, action: impl Fn(&mut S, String) + 'static) -> Self {
        self.on_change = Some(Rc::new(action));
        self
    }

    /// 单行输入框按回车做什么。
    pub fn on_submit(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_submit = Some(Rc::new(action));
        self
    }

    /// 该不该有键盘焦点（按 `/` 跳到搜索框）。和 [`Self::on_focus`] 一起用：点进去、按 Esc
    /// 出来也交回应用，两边对得上。
    pub fn focused(mut self, focused: bool) -> Self {
        self.wants_focus = Some(focused);
        self
    }

    /// 焦点来了、走了做什么。
    pub fn on_focus(mut self, action: impl Fn(&mut S, bool) + 'static) -> Self {
        self.on_focus = Some(Rc::new(action));
        self
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.frame.width = width.into();
        self
    }

    /// 放字的那一块（物理像素）。
    fn inner(&self, bounds: Rect, scale: f32) -> Rect {
        let px = |logical: f32| (logical * scale).round() as i32;
        let left = if self.icon.is_some() {
            px(PADDING + ICON + ICON_GAP)
        } else {
            px(PADDING)
        };
        let vertical = match self.lines {
            Lines::Single => 0,
            Lines::Multi { .. } => px(PADDING_Y),
        };
        Rect::from_edges(
            bounds.x + left,
            bounds.y + vertical,
            bounds.right() - px(PADDING),
            bounds.bottom() - vertical,
        )
    }

    /// 字的左上角：单行竖着居中、横着挪过；多行从放字那一块的左上角开始。
    fn text_origin(&self, inner: Rect, shaped: &Shaped) -> (i32, i32) {
        match self.lines {
            Lines::Single => {
                let top = ((inner.height as f32 - shaped.text.line_height()) / 2.0).round() as i32;
                (inner.x - shaped.scroll as i32, inner.y + top)
            }
            Lines::Multi { .. } => (inner.x, inner.y),
        }
    }

    /// 窗口里 `(x, y)` 对着显示内容的第几个字节。
    fn hit(&self, bounds: Rect, x: f64, y: f64) -> Option<usize> {
        let shaped = self.shaped.as_ref()?;
        let (left, top) = self.text_origin(self.inner(bounds, shaped.scale), shaped);
        Some(
            shaped
                .text
                .hit(x as f32 - left as f32, y as f32 - top as f32),
        )
    }

    /// 编辑完：字变了重排、交给应用；只挪了光标、改了选中就不用重排，照旧能按位置找字。
    /// 剪切、复制、粘贴（读到了交回来，见 [`Event::Pasted`]）、全选：快捷键和右键菜单都走这里。
    fn edit_command(&mut self, command: EditCommand, cx: &mut EventCx<'_, S>) {
        match command {
            EditCommand::Cut | EditCommand::Copy if self.edit.selection().is_some() => {
                cx.copy(Transfer::Text(self.edit.selected_text().to_owned()));
                if command == EditCommand::Cut {
                    self.edit.insert("");
                    self.edited(cx);
                }
            }
            EditCommand::Cut | EditCommand::Copy => {}
            EditCommand::Paste => cx.paste(TAKES),
            EditCommand::SelectAll => {
                self.edit.select_all();
                cx.select_primary(self.edit.selected_text());
                self.edited(cx);
            }
        }
    }

    fn edited(&mut self, cx: &mut EventCx<'_, S>) {
        let shown = self.edit.displayed();
        let single = self.lines == Lines::Single;
        match &mut self.shaped {
            Some(shaped) if shaped.text.text() == shown.text => {
                shaped.follow(shown, single);
                cx.invalidate(Change::PAINT);
            }
            _ => {
                self.shaped = None;
                cx.invalidate(Change::LAYOUT | Change::PAINT);
            }
        }
        if self.edit.text() != self.value {
            if let Some(action) = self.on_change.clone() {
                let text = self.edit.text().to_owned();
                cx.update(|app| action(app, text));
            }
        }
    }

    /// 粘贴、拖进来的东西插到光标处：文件按路径一个一行；单行里的换行换成空格。
    fn insert_transfer(&mut self, transfer: &Transfer) {
        let text = match transfer {
            Transfer::Text(text) => text.clone(),
            Transfer::Files(files) => files.join("\n"),
            // 粘贴、接住时只要文字和文件（`TAKES`），平台不会交图片过来。
            Transfer::Image { .. } => return,
        };
        let text = match self.lines {
            Lines::Single => text.replace(['\r', '\n'], " "),
            Lines::Multi { .. } => text,
        };
        self.edit.insert(&text);
    }

    /// 多行里的上下键、Home、End：按排出来的行挪。返回用掉没有。
    fn move_by_line(&mut self, key: Key, extend: bool) -> bool {
        let (Lines::Multi { .. }, Some(shaped)) = (self.lines, &self.shaped) else {
            return false;
        };
        let cursor = self.edit.cursor();
        let caret = shaped.text.caret(cursor);
        let middle = caret.top + caret.height / 2.0;
        let target = match key {
            Key::Up | Key::Down => {
                let column = *self.column.get_or_insert(caret.x);
                shaped
                    .text
                    .vertical(cursor, if key == Key::Up { -1 } else { 1 }, column)
            }
            Key::Home => shaped.text.hit(0.0, middle),
            Key::End => shaped.text.hit(f32::MAX, middle),
            _ => return false,
        };
        if extend {
            self.edit.extend_to(target);
        } else {
            self.edit.place_cursor(target);
        }
        true
    }
}

impl<S: 'static> Widget<S> for TextInput<S> {
    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<Node> {
        let mut node = Node::new(match self.lines {
            Lines::Single => Role::TextInput,
            Lines::Multi { .. } => Role::MultilineTextInput,
        });
        node.set_value(self.value.as_str());
        if !self.placeholder.is_empty() {
            node.set_placeholder(self.placeholder.as_str());
        }
        node.add_action(Action::Focus);
        Some(node)
    }
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: TextInput<S> = newer(newer_widget);
        let mut change =
            Change::layout_if(&(self.frame, self.lines), &(incoming.frame, incoming.lines));
        // 应用里的值和框里的不一样（应用在别处改了，或者没接受刚打的字）：照应用的来。
        if incoming.value != self.edit.text() {
            self.edit.set_text(incoming.value.clone());
            self.shaped = None;
            change |= Change::LAYOUT | Change::PAINT;
        }
        if self.placeholder != incoming.placeholder {
            self.shaped = None;
            change |= Change::LAYOUT | Change::PAINT;
        }
        change |= Change::paint_if(
            &(self.invalid, &self.icon),
            &(incoming.invalid, &incoming.icon),
        );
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
        self.on_change = incoming.on_change;
        self.on_submit = incoming.on_submit;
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
        let width = constraints
            .fit(self.frame, Extent::new(cx.px(200.0), 0.0), scale)
            .width;
        let room = self.inner(Rect::new(0, 0, width as i32, 0), scale).width as f32;
        let size = cx.font_px(cx.theme().body);
        let wrap = match self.lines {
            Lines::Single => None,
            Lines::Multi { .. } => Some(room),
        };
        let stale = self
            .shaped
            .as_ref()
            .is_none_or(|shaped| shaped.size != size || shaped.wrap != wrap);
        if stale {
            let shown = self.edit.displayed();
            let text = cx.text();
            let paragraph = text.paragraph(&shown.text, size, FontWeight::Regular, wrap);
            let placeholder = text.paragraph(&self.placeholder, size, FontWeight::Regular, wrap);
            let mut shaped = Shaped {
                size,
                scale,
                wrap,
                empty: shown.text.is_empty(),
                text: paragraph,
                placeholder,
                cursor: 0,
                preedit: None,
                selection: None,
                scroll: 0.0,
                room,
                caret_width: cx.px(CARET),
            };
            shaped.follow(shown, self.lines == Lines::Single);
            self.shaped = Some(shaped);
        }
        let shaped = self.shaped.as_ref().expect("刚排好");
        let height = match self.lines {
            Lines::Single => cx.px(HEIGHT),
            Lines::Multi { rows } => {
                let content = shaped
                    .text
                    .height()
                    .max(rows as f32 * shaped.text.line_height());
                content + 2.0 * cx.px(PADDING_Y)
            }
        };
        constraints.fit(self.frame, Extent::new(width, height), scale)
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let Some(shaped) = &self.shaped else {
            return;
        };
        let (bounds, palette) = (cx.bounds, &cx.theme.palette);
        let radius = cx.px(cx.theme.radius.control);
        let focus = f32::from(self.painted.1) / 255.0;
        let ring_color = if self.invalid {
            palette.danger
        } else {
            palette.accent
        };
        let ring_alpha = if self.invalid { 1.0 } else { focus };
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
            false => f32::from(self.painted.0) / 255.0,
        };
        painter.fill_rounded_rect(
            bounds,
            radius,
            palette.high.over(palette.state_layer(0.03 * hover)),
        );
        if let Some(icon) = &self.icon {
            let side = cx.px(ICON).round() as i32;
            let top = match self.lines {
                Lines::Single => bounds.y + (bounds.height - side) / 2,
                Lines::Multi { .. } => bounds.y + cx.px(PADDING_Y).round() as i32,
            };
            draw_icon(
                painter,
                icon,
                Rect::new(bounds.x + cx.px(PADDING).round() as i32, top, side, side),
                palette.muted,
            );
        }
        let inner = self.inner(bounds, cx.scale);
        // 光标在最右边时有两个像素宽，裁的时候给它留出来。
        let mut inside = painter.clipped(Rect::from_edges(
            inner.x,
            inner.y,
            inner.right() + cx.px(CARET).round() as i32,
            inner.bottom(),
        ));
        let (x, y) = self.text_origin(inner, shaped);
        if shaped.empty {
            shaped
                .placeholder
                .draw(&mut inside, cx.text, (inner.x, y), palette.faint);
        } else {
            if let Some(range) = shaped.selection.clone().filter(|_| self.has_focus) {
                for span in shaped.text.spans(range) {
                    inside.fill_rect(span.translate(x, y), palette.accent_soft);
                }
            }
            shaped.text.draw(&mut inside, cx.text, (x, y), palette.text);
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
        if focus > 0.5 && shaped.selection.is_none() {
            if let Some(caret) = self.caret(bounds) {
                inside.fill_rect(caret, ring_color.with_alpha(focus));
            }
        }
    }

    fn reach(&self) -> f32 {
        RING
    }

    fn hover_spot(&self, bounds: Rect, scale: f32, theme: &Theme) -> Option<Spot> {
        self.on_change
            .as_ref()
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
                    match self.clicks.press(cx, *x, *y) {
                        1 => self.edit.place_cursor(byte),
                        2 => self.edit.select(shaped.text.word_at(byte)),
                        _ => match self.lines {
                            Lines::Single => self.edit.select_all(),
                            Lines::Multi { .. } => self.edit.select(shaped.text.line_at(byte)),
                        },
                    }
                    self.dragging = true;
                    self.column = None;
                    cx.capture_pointer();
                    self.edited(cx);
                }
                Status::Handled
            }
            Event::PointerMoved { x, y } if self.dragging => {
                if let Some(byte) = self.hit(cx.bounds(), *x, *y) {
                    self.edit.extend_to(byte);
                    self.edited(cx);
                }
                Status::Handled
            }
            Event::PointerReleased { .. } if self.dragging => {
                self.dragging = false;
                cx.select_primary(self.edit.selected_text());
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
                    self.edit.place_cursor(byte);
                    self.column = None;
                    self.edited(cx);
                }
                cx.paste_primary(TAKES);
                Status::Handled
            }
            Event::Key(input) if input.key == Key::Escape => {
                cx.release_focus();
                Status::Handled
            }
            Event::PressedElsewhere => {
                cx.release_focus();
                Status::Handled
            }
            Event::Key(input) if input.key == Key::Enter => {
                match (self.lines, self.on_submit.clone()) {
                    (Lines::Multi { .. }, _) => {
                        self.edit.insert("\n");
                        self.column = None;
                        self.edited(cx);
                        Status::Handled
                    }
                    (Lines::Single, Some(submit)) => {
                        cx.update(|app| submit(app));
                        Status::Handled
                    }
                    (Lines::Single, None) => Status::Ignored,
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
                Status::Handled
            }
            Event::DragOver { offered, .. } if offered.text || offered.files => {
                cx.accept_drop(TAKES);
                Status::Handled
            }
            Event::Drop { x, y, transfer } => {
                if let Some(byte) = self.hit(cx.bounds(), *x, *y) {
                    self.edit.place_cursor(byte);
                }
                self.insert_transfer(transfer);
                cx.request_focus();
                self.edited(cx);
                Status::Handled
            }
            Event::Key(input) => {
                if !matches!(input.key, Key::Up | Key::Down) {
                    self.column = None;
                }
                let used =
                    self.move_by_line(input.key, input.modifiers.shift) || self.edit.key(input);
                if !used {
                    return Status::Ignored;
                }
                // Shift 加方向键选的，每按一下选好一次。
                if input.modifiers.shift {
                    cx.select_primary(self.edit.selected_text());
                }
                self.edited(cx);
                Status::Handled
            }
            Event::Ime(input) => {
                self.edit.ime(input.clone());
                self.edited(cx);
                Status::Handled
            }
            Event::Hovered(inside) => {
                self.hover.set_target(f64::from(u8::from(*inside)));
                Status::Ignored
            }
            Event::Focused(focused) => {
                self.has_focus = *focused;
                self.focus.set_target(f64::from(u8::from(*focused)));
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
            _ => Status::Ignored,
        }
    }

    fn wants_focus(&self) -> bool {
        self.wants_focus == Some(true)
    }

    fn focusable(&self) -> bool {
        true
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.hover.step(seconds);
        self.focus.step(seconds);
        let byte = |value: f64| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
        let look = (byte(self.hover.value()), byte(self.focus.value()));
        let change = Change::paint_if(&self.painted, &look);
        self.painted = look;
        Animation {
            change,
            running: !self.hover.is_settled() || !self.focus.is_settled(),
            ..Animation::IDLE
        }
    }

    fn pointer_shape(&self) -> PointerShape {
        PointerShape::Text
    }

    fn text_cursor(&self, bounds: Rect) -> Option<Rect> {
        self.caret(bounds)
    }
}

impl<S: 'static> TextInput<S> {
    /// 光标那一道竖线（物理像素）。
    fn caret(&self, bounds: Rect) -> Option<Rect> {
        let shaped = self.shaped.as_ref()?;
        let (x, y) = self.text_origin(self.inner(bounds, shaped.scale), shaped);
        let caret = shaped.text.caret(shaped.cursor);
        let width = (CARET * shaped.scale).round().max(1.0) as i32;
        Some(Rect::new(
            x + caret.x.round() as i32,
            y + caret.top.round() as i32,
            width,
            caret.height.round() as i32,
        ))
    }
}

crate::into_element!(generic TextInput);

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
