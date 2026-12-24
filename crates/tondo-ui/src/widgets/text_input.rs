//! 输入框：单行（`text_input`）和多行（`text_area`）。打字、输入法、选中（拖、Shift 加方向键、Shift 加点、
//! 双击选词、三击全选或选一行，接着拖按词、按行扩，选好的进主选区）、中键粘贴主选区、撤销重做、按词挪删；
//! 显示的永远是应用里的值。光标、选中、横着滚、长高怎么动见 `text_input_motion.rs`。

use std::ops::Range;
use std::rc::Rc;

use tondo::accesskit::{Action, Node, Role};
use tondo::{
    DisplayedText, FontWeight, Key, Painter, Paragraph, PointerButton, PointerShape, Rect,
    TextEdit, TextSystem, TransferKinds,
};

use super::edit_menu::{EditCommand, EditMenu, Editing};
use super::icon::{draw_icon, Icon};
use super::press::{Clicks, Stretch};
use crate::glow::Spot;
use crate::theme::Theme;
use crate::units::{fill, Constraints, Extent, Frame, Length};
use crate::widget::{
    newer, AccessCx, Animation, Change, Children, Event, EventCx, LayoutCx, PaintCx, Status, Widget,
};
use motion::{CaretBox, Motion};

/// 单行框多高（逻辑像素）。确定按钮从框尾巴上扯下来时，连着的那块也这么高（[`super::split_button`]）。
pub(crate) const HEIGHT: f32 = 40.0;
/// 字离左右边多远（逻辑像素）；多行时离上下边多远。
const PADDING: f32 = 14.0;
const PADDING_Y: f32 = 10.0;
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

/// 一行还是多行。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lines {
    /// 不折行，太长了横着挪；回车是提交。
    Single,
    /// 按宽度折行，至少 `rows` 行高，内容多了跟着长高；回车是换行。
    Multi { rows: u32 },
}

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
    /// 上次排版定下的高（对齐到整像素之前）：单行的字按它竖着居中。
    height: f32,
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
    /// 放字那一块多宽、光标多宽（物理像素）：单行太长时按它们算往左挪多少，光标总在看得见的地方。
    room: f32,
    caret_width: f32,
}

impl Shaped {
    /// 字换成 `shown` 这段，字号、折行宽照旧；交回原来排好的那段（打字的动画要从它出发）。
    fn reshape(&mut self, text: &mut TextSystem, shown: &str) -> Paragraph {
        let fresh = text.paragraph(shown, self.size, FontWeight::Regular, self.wrap);
        self.empty = shown.is_empty();
        std::mem::replace(&mut self.text, fresh)
    }

    /// 光标、选中、拼写换成 `shown` 里的。
    fn follow(&mut self, shown: DisplayedText) {
        self.cursor = shown.cursor;
        self.preedit = shown.preedit;
        self.selection = shown.selection;
    }

    /// 整个框该多高：单行固定，多行装得下所有行、至少 `rows` 行。
    fn height(&self, lines: Lines) -> f32 {
        match lines {
            Lines::Single => HEIGHT * self.scale,
            Lines::Multi { rows } => {
                let content = self
                    .text
                    .height()
                    .max(rows as f32 * self.text.line_height());
                content + 2.0 * PADDING_Y * self.scale
            }
        }
    }
}

/// 单行输入框。`value` 是应用里的值，改了通过 `on_change` 交回应用。
pub fn text_input<S: 'static>(value: impl Into<String>) -> TextInput<S> {
    field(value.into(), Lines::Single, Shown::Plain)
}

/// 密码框：单行，每个字画成一个点；选中的不能复制、剪切，也不进主选区（别处中键粘不出密码）；双击就全选（密码里
/// 没有词）。
pub fn password_input<S: 'static>(value: impl Into<String>) -> TextInput<S> {
    field(value.into(), Lines::Single, Shown::Masked)
}

/// 多行输入框：按宽度折行，至少三行高，内容多了跟着长高（要限高就放进 `scroll`）。
pub fn text_area<S: 'static>(value: impl Into<String>) -> TextInput<S> {
    field(value.into(), Lines::Multi { rows: 3 }, Shown::Plain)
}

fn field<S: 'static>(value: String, lines: Lines, shown: Shown) -> TextInput<S> {
    let mut edit = TextEdit::default();
    edit.set_text(value.clone());
    TextInput {
        motion: Motion::new(value.is_empty()),
        value,
        placeholder: String::new(),
        invalid: false,
        icon: None,
        clear: None,
        over_clear: false,
        lines,
        shown,
        on_change: None,
        on_submit: None,
        on_cancel: None,
        on_past_end: None,
        on_backspace_when_empty: None,
        select_on_focus: None,
        select_all_requests: 0,
        wants_focus: None,
        autofocus: false,
        on_focus: None,
        has_focus: false,
        frame: Frame {
            width: fill(),
            height: Length::Hug,
        },
        edit,
        shaped: None,
        clicks: Clicks::default(),
        stretch: Stretch::default(),
        dragging: false,
        column: None,
        height: 0.0,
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

    /// 有字时最右边出一个叉，点了清空，光标留在框里。`label` 是读屏软件念的名字。
    pub fn clearable(mut self, label: impl Into<String>) -> Self {
        self.clear = Some(label.into());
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
        self.motion.invalid_from_start(invalid);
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

    /// 按 Esc 做什么（放弃改名）：先做它，焦点再走。和点到别处走了焦点分得开。
    pub fn on_cancel(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_cancel = Some(Rc::new(action));
        self
    }

    /// 光标已经在最后、没选着字时按 → 或 End 做什么（收下灰着接在后面的建议，像终端里那样）。不给时照常挪光标。
    pub fn on_past_end(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_past_end = Some(Rc::new(action));
        self
    }

    /// 框已经空着时按退格做什么（删掉前面的标签）。删最后一个字的那一下不算。
    pub fn on_backspace_when_empty(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_backspace_when_empty = Some(Rc::new(action));
        self
    }

    /// 拿到焦点时选中 `range`（字节）：改名时选中不带扩展名的那段，打字直接换掉它。
    pub fn select_on_focus(mut self, range: Range<usize>) -> Self {
        self.select_on_focus = Some(range);
        self
    }

    /// 框已经开着、有焦点时应用要把字全选上（再按一次编辑地址的快捷键）：每要一次把 `requests` 加一。
    pub fn select_all_requests(mut self, requests: u64) -> Self {
        self.select_all_requests = requests;
        self
    }

    /// 该不该有键盘焦点（按 `/` 跳到搜索框）。和 [`Self::on_focus`] 一起用：点进去、按 Esc
    /// 出来也交回应用，两边对得上。
    pub fn focused(mut self, focused: bool) -> Self {
        self.wants_focus = Some(focused);
        self
    }

    /// 一出现就拿键盘焦点，之后焦点去了别处也不抢回来（打开的查找条：点进正文选字，焦点留在正文）。应用不用记
    /// 焦点在不在这里；要记的用 [`Self::focused`]。
    pub fn autofocus(mut self) -> Self {
        self.autofocus = true;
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
        let vertical = match self.lines {
            Lines::Single => 0,
            Lines::Multi { .. } => px(PADDING_Y),
        };
        Rect::from_edges(
            bounds.x + self.text_left(scale),
            bounds.y + vertical,
            bounds.right() - px(self.text_right()),
            bounds.bottom() - vertical,
        )
    }

    /// 字离框的左边多远（物理像素）：有图标时让过图标。
    fn text_left(&self, scale: f32) -> i32 {
        let logical = match self.icon {
            Some(_) => PADDING + ICON + ICON_GAP,
            None => PADDING,
        };
        (logical * scale).round() as i32
    }

    /// 字的左上角离框的左上角多远（单行还没往左挪）：单行按排版给的高竖着居中，多行从上边的留白下面开始。
    /// 只看排版，不看框被摆在哪：框落在小数像素上、对齐到整像素时高差一点，字也不跟着挪，只重画光标那一小块时
    /// 才算得准。
    fn text_offset(&self, shaped: &Shaped) -> (i32, i32) {
        let top = match self.lines {
            Lines::Single => ((self.height - shaped.text.line_height()) / 2.0).round() as i32,
            Lines::Multi { .. } => (PADDING_Y * shaped.scale).round() as i32,
        };
        (self.text_left(shaped.scale), top)
    }

    /// 单行往左挪了 `scroll` 时字的左上角（窗口里，物理像素）；多行不横着挪。
    fn text_origin(&self, bounds: Rect, shaped: &Shaped, scroll: f32) -> (i32, i32) {
        let (left, top) = self.text_offset(shaped);
        (bounds.x + left - scroll.round() as i32, bounds.y + top)
    }

    /// 光标那一道竖线按什么画：字的左上角离框多远，多宽多高。
    fn caret_box(&self, shaped: &Shaped) -> CaretBox {
        CaretBox {
            origin: self.text_offset(shaped),
            width: (CARET * shaped.scale).round().max(1.0),
            height: shaped.text.caret(shaped.cursor).height.round(),
        }
    }

    /// 窗口里 `(x, y)` 对着显示内容的第几个字节（按正画着的位置，横着滚到一半也对得上）。
    fn hit(&self, bounds: Rect, x: f64, y: f64) -> Option<usize> {
        let shaped = self.shaped.as_ref()?;
        let (left, top) = self.text_origin(bounds, shaped, self.motion.scroll());
        Some(
            shaped
                .text
                .hit(x as f32 - left as f32, y as f32 - top as f32),
        )
    }
}

impl<S: 'static> Widget<S> for TextInput<S> {
    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<Node> {
        let mut node = Node::new(match (self.lines, self.shown) {
            (Lines::Single, Shown::Masked) => Role::PasswordInput,
            (Lines::Single, Shown::Plain) => Role::TextInput,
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
        let width = constraints
            .fit(self.frame, Extent::new(cx.px(200.0), 0.0), scale)
            .width;
        let room = self.inner(Rect::new(0, 0, width as i32, 0), scale).width as f32;
        let size = cx.font_px(cx.theme().text.body);
        let wrap = match self.lines {
            Lines::Single => None,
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
            let paragraph = text.paragraph(&shown.text, size, FontWeight::Regular, wrap);
            let placeholder = text.paragraph(&self.placeholder, size, FontWeight::Regular, wrap);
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
        let extent = constraints.fit(self.frame, Extent::new(width, self.motion.height()), scale);
        self.height = extent.height;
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
                Lines::Multi { .. } => bounds.y + cx.px(PADDING_Y).round() as i32,
            };
            draw_icon(
                painter,
                icon,
                Rect::new(bounds.x + cx.px(PADDING).round() as i32, top, side, side),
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
        let inner = self.inner(bounds, cx.scale);
        // 光标在最右边时有两个像素宽，裁的时候给它留出来。
        let mut inside = painter.clipped(Rect::from_edges(
            inner.x,
            inner.y,
            inner.right() + cx.px(CARET).round() as i32,
            inner.bottom(),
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
                for [left, top, right, bottom] in motion.selection_rows(&shaped.text.spans(range)) {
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
        if self.clear_on(event, cx) {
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
                        Status::Handled
                    }
                    (Lines::Single, Some(submit)) => {
                        self.motion.flash();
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
                if !matches!(input.key, Key::Up | Key::Down) {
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
                Status::Handled
            }
            Event::Ime(input) => {
                self.edit.ime(input.clone());
                self.edited(cx);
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
        self.motion.step(seconds, caret)
    }

    fn pointer_shape(&self) -> PointerShape {
        match self.over_clear {
            true => PointerShape::Pointer,
            false => PointerShape::Text,
        }
    }

    fn text_cursor(&self, bounds: Rect) -> Option<Rect> {
        self.caret(bounds)
    }
}

crate::into_element!(generic TextInput);

#[path = "text_input_clear.rs"]
mod clear;
#[path = "text_input_edit.rs"]
mod edit;
pub(crate) use edit::clipboard_key;
#[path = "text_input_motion.rs"]
mod motion;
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
