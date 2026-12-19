//! Tondo 画的终端网格：画屏幕（背景、选区、光标、下划线、字），认鼠标（选区、主选区、中键粘贴、上报给程序、
//! 滚轮、Ctrl+点链接）和输入法上屏的字。键盘的键不在这里：拿着焦点时控件不用掉键，键交给状态机，状态机按
//! 终端的规矩打进去（和 iced 版同一份）。
//!
//! 要画的按格子算好（`paint`，和 iced 版同一个纯函数）：描述换了、自己选了字、滚了时重算一次，算出来一样就
//! 不重画。字按状态机的格宽一个字一格放，不按 Tondo 字体的字宽。

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Instant;

use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::Side;
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::search::Match;
use alacritty_terminal::term::TermMode;
use alacritty_terminal::vte::ansi::CursorShape;
use tondo::{
    Color, FontStyle, FontWeight, ImeInput, Modifiers, Painter, PointerButton, PointerShape, Rect,
    ScrollDelta, TextLine, Transfer, TransferKinds,
};
use tondo_ui::{
    newer, Change, Constraints, Element, Event, EventCx, Extent, Frame, LayoutCx, PaintCx, Status,
    Widget,
};

use super::MainShell;
use crate::model::Message;
use crate::terminal_panel::emulator::{grid_point, SharedTerm};
use crate::terminal_panel::grid::paint::{paint, GridMarks, GridPaint, Highlight, StrokeKind};
use crate::terminal_panel::input::{mouse_report, wheel_as_arrows, MouseAction, ReportedButton};
use crate::terminal_panel::links::{link_at, ScreenSpan, TerminalLink};
use crate::terminal_panel::palette::Palette;
use crate::terminal_panel::search::TerminalSearch;
use crate::terminal_panel::session::{SessionId, TerminalSession};
use crate::terminal_panel::view::{cell_width, CELL_HEIGHT, FONT_SIZE};
use crate::terminal_panel::TerminalPanelMessage;

/// 下划线、删除线的粗细；光标竖线、下划线形状的粗细（逻辑像素）。
const STROKE_WIDTH: f32 = 1.0;
const CURSOR_STROKE_WIDTH: f32 = 2.0;
/// 滚轮一格滚几行。
const WHEEL_LINES_PER_NOTCH: f64 = 3.0;

const TEXT: TransferKinds = TransferKinds {
    text: true,
    files: false,
    image: false,
};

pub(super) struct TerminalGrid {
    session: SessionId,
    term: SharedTerm,
    palette: Palette,
    highlight: Highlight,
    /// 状态机说键盘归终端。
    wants_focus: bool,
    has_focus: bool,
    /// 开着回看搜索时的匹配、正指着的那一个。
    matches: Vec<Match>,
    current: Option<Match>,
    painted: GridPaint,
    /// 一格多宽多高、字号（物理像素），排版时按缩放定。
    cell: (f32, f32),
    font: f32,
    /// 上一回画过的各段字：下一回同样的直接拿来画，不再排。
    lines: RefCell<HashMap<(String, bool, bool), TextLine>>,
    modifiers: Modifiers,
    /// 左键按着在拖选区。
    selecting: bool,
    /// 上一次按下：什么时候、在哪一格、连着第几下（双击选词、三击选行）。
    last_click: Option<(Instant, (usize, usize), u8)>,
    /// 上报给程序时按着的键，和上次报过的格子（移动只在换格时报）。
    reported: Option<ReportedButton>,
    last_reported_cell: Option<(usize, usize)>,
    /// 触控板一次滚不满一行时攒着。
    wheel_lines: f64,
    /// 按着 Ctrl 时指针下的链接：画下划线，点了打开。
    ctrl_link: Option<(TerminalLink, ScreenSpan)>,
    /// 指针在哪（窗口里的物理像素），Ctrl 按下、松开时按它认链接。
    pointer: Option<(f64, f64)>,
    /// 输入法还没上屏的拼写：画在光标那一格上，带下划线。
    preedit: Option<String>,
}

/// 标签 `session` 的网格：`focused` 是状态机说键盘归终端，`search` 是这个标签开着的回看搜索。
pub(super) fn terminal_grid(
    session: &TerminalSession,
    focused: bool,
    search: Option<&TerminalSearch>,
    theme: &iced::Theme,
) -> Element<MainShell> {
    Element::new(TerminalGrid {
        session: session.id,
        term: session.emulator.shared(),
        palette: Palette::for_theme(theme),
        highlight: Highlight::for_theme(theme),
        wants_focus: focused,
        has_focus: false,
        matches: search.map_or_else(Vec::new, |search| search.matches().to_vec()),
        current: search.and_then(TerminalSearch::current).cloned(),
        painted: GridPaint::default(),
        cell: (0.0, 0.0),
        font: 0.0,
        lines: RefCell::default(),
        modifiers: Modifiers::default(),
        selecting: false,
        last_click: None,
        reported: None,
        last_reported_cell: None,
        wheel_lines: 0.0,
        ctrl_link: None,
        pointer: None,
        preedit: None,
    })
}

/// 指针在的格子（出了网格贴到边上的格子），和指在格子的左半还是右半。
#[derive(Clone, Copy, Debug)]
struct GridCell {
    line: usize,
    column: usize,
    side: Side,
}

impl TerminalGrid {
    /// 按现在的屏幕重算要画的：变了说一声要重画。
    fn repaint(&mut self) -> Change {
        let marks = GridMarks {
            link: self.ctrl_link.as_ref().map(|(_, span)| *span),
            matches: &self.matches,
            current_match: self.current.as_ref(),
        };
        let painted = {
            let term = self.term.lock();
            paint(
                term.renderable_content(),
                &self.palette,
                self.highlight,
                self.wants_focus,
                marks,
            )
        };
        let change = Change::paint_if(&self.painted, &painted);
        self.painted = painted;
        change
    }

    fn session<'a>(&self, cx: &'a EventCx<'_, MainShell>) -> Option<&'a TerminalSession> {
        cx.app()
            .browser
            .terminal_panel
            .tabs
            .iter()
            .map(|tab| &tab.session)
            .find(|session| session.id == self.session)
    }

    fn cell_at(&self, bounds: Rect, (x, y): (f64, f64)) -> GridCell {
        let term = self.term.lock();
        let (columns, lines) = (term.columns(), term.screen_lines());
        drop(term);
        let along = ((x - f64::from(bounds.x)).max(0.0) / f64::from(self.cell.0)) as f32;
        let line = ((y - f64::from(bounds.y)).max(0.0) / f64::from(self.cell.1)) as usize;
        let column = along as usize;
        let side = match column >= columns || along.fract() >= 0.5 {
            true => Side::Right,
            false => Side::Left,
        };
        GridCell {
            line: line.min(lines.saturating_sub(1)),
            column: column.min(columns.saturating_sub(1)),
            side,
        }
    }

    fn report(&self, cx: &EventCx<'_, MainShell>, action: MouseAction, cell: GridCell) {
        let Some(session) = self.session(cx) else {
            return;
        };
        let mode = session.emulator.mode();
        let modifiers = super::keys::modifiers(self.modifiers);
        if let Some(bytes) = mouse_report(action, cell.line, cell.column, modifiers, mode) {
            session.write_input(&bytes);
        }
    }

    /// 程序要鼠标（vim、htop、mc）时报给它；按住 Shift 照常选区、粘贴（终端通行做法）。
    fn reporting(&self) -> bool {
        self.term.lock().mode().intersects(TermMode::MOUSE_MODE) && !self.modifiers.shift
    }

    /// 一击、双击、三击分别按字、按词、按行选；Shift+点击把已有的选区扩到这里。
    fn start_selection(&mut self, cx: &EventCx<'_, MainShell>, cell: GridCell) {
        let now = cx.now();
        let clicks = match self.last_click {
            Some((at, place, count))
                if now.duration_since(at) <= cx.double_click()
                    && place == (cell.line, cell.column) =>
            {
                count % 3 + 1
            }
            _ => 1,
        };
        self.last_click = Some((now, (cell.line, cell.column), clicks));
        self.selecting = true;
        let mut term = self.term.lock();
        let point = grid_point(&term, cell.line, cell.column);
        if self.modifiers.shift {
            if let Some(selection) = term.selection.as_mut() {
                selection.update(point, cell.side);
                return;
            }
        }
        let kind = match clicks {
            1 => SelectionType::Simple,
            2 => SelectionType::Semantic,
            _ => SelectionType::Lines,
        };
        term.selection = Some(Selection::new(kind, point, cell.side));
    }

    /// 按着 Ctrl 时认指针下的链接；变了重画。
    fn refresh_ctrl_link(&mut self, bounds: Rect) -> Change {
        let link = match (self.pointer, self.modifiers.ctrl) {
            (Some(at), true) if bounds.contains(at.0, at.1) => {
                let cell = self.cell_at(bounds, at);
                link_at(&self.term.lock(), cell.line, cell.column)
            }
            _ => None,
        };
        if link == self.ctrl_link {
            return Change::NONE;
        }
        self.ctrl_link = link;
        self.repaint()
    }

    fn pressed(&mut self, cx: &mut EventCx<'_, MainShell>, at: (f64, f64), button: PointerButton) {
        cx.request_focus();
        cx.update(|shell| {
            shell.dispatch(Message::TerminalPanel(TerminalPanelMessage::GridPressed))
        });
        // Ctrl+点击打开链接，程序要鼠标也一样（终端里 Ctrl+点击通常就是打开）。
        if let (PointerButton::Primary, Some((link, _))) = (button, self.ctrl_link.clone()) {
            let opened = Message::TerminalPanel(TerminalPanelMessage::LinkOpened(link));
            cx.update(move |shell| shell.dispatch(opened));
            return;
        }
        let cell = self.cell_at(cx.bounds(), at);
        let reported = match button {
            PointerButton::Primary => Some(ReportedButton::Left),
            PointerButton::Middle => Some(ReportedButton::Middle),
            PointerButton::Secondary => Some(ReportedButton::Right),
            PointerButton::Other => None,
        };
        if let (true, Some(reported)) = (self.reporting(), reported) {
            self.reported = Some(reported);
            self.last_reported_cell = Some((cell.line, cell.column));
            self.report(cx, MouseAction::Press(reported), cell);
            return;
        }
        match button {
            PointerButton::Primary => {
                self.start_selection(cx, cell);
                cx.capture_pointer();
                let change = self.repaint();
                cx.invalidate(change);
            }
            PointerButton::Middle => cx.paste_primary(TEXT),
            PointerButton::Secondary | PointerButton::Other => {}
        }
    }

    fn released(&mut self, cx: &mut EventCx<'_, MainShell>, at: (f64, f64)) {
        if let Some(reported) = self.reported.take() {
            let cell = self.cell_at(cx.bounds(), at);
            self.last_reported_cell = None;
            self.report(cx, MouseAction::Release(reported), cell);
            return;
        }
        if !self.selecting {
            return;
        }
        self.selecting = false;
        // 选中即进主选区：在别的程序里中键就能粘出来。
        let text = self.term.lock().selection_to_string();
        match text {
            Some(text) if !text.is_empty() => cx.select_primary(&text),
            _ => self.term.lock().selection = None,
        }
        let change = self.repaint();
        cx.invalidate(change);
    }

    fn moved(&mut self, cx: &mut EventCx<'_, MainShell>, at: (f64, f64)) {
        self.pointer = Some(at);
        let bounds = cx.bounds();
        let change = self.refresh_ctrl_link(bounds);
        cx.invalidate(change);
        if self.selecting {
            let cell = self.cell_at(bounds, at);
            {
                let mut term = self.term.lock();
                let point = grid_point(&term, cell.line, cell.column);
                if let Some(selection) = term.selection.as_mut() {
                    selection.update(point, cell.side);
                }
            }
            let change = self.repaint();
            cx.invalidate(change);
            return;
        }
        if !self.reporting() || (self.reported.is_none() && !bounds.contains(at.0, at.1)) {
            return;
        }
        let cell = self.cell_at(bounds, at);
        if self.last_reported_cell == Some((cell.line, cell.column)) {
            return;
        }
        self.last_reported_cell = Some((cell.line, cell.column));
        self.report(
            cx,
            MouseAction::Move {
                held: self.reported,
            },
            cell,
        );
    }

    fn scrolled(&mut self, cx: &mut EventCx<'_, MainShell>, at: (f64, f64), delta: ScrollDelta) {
        // 往下滚是负的行数（屏幕往回看是正的）。
        self.wheel_lines -= match delta {
            ScrollDelta::Steps(steps) => steps * WHEEL_LINES_PER_NOTCH,
            ScrollDelta::Pixels(pixels) => pixels / f64::from(self.cell.1),
            ScrollDelta::Released => 0.0,
        };
        let lines = self.wheel_lines.trunc() as i32;
        if lines == 0 {
            return;
        }
        self.wheel_lines -= f64::from(lines);
        let mode = *self.term.lock().mode();
        if self.reporting() {
            let cell = self.cell_at(cx.bounds(), at);
            let action = match lines > 0 {
                true => MouseAction::WheelUp,
                false => MouseAction::WheelDown,
            };
            for _ in 0..lines.unsigned_abs() {
                self.report(cx, action, cell);
            }
        } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL)
            && !self.modifiers.shift
        {
            // less、man 这类全屏程序：滚轮滚的是内容，不是回看。
            if let Some(session) = self.session(cx) {
                session.write_input(&wheel_as_arrows(lines));
            }
        } else {
            self.term.lock().scroll_display(Scroll::Delta(lines));
            let change = self.repaint();
            cx.invalidate(change);
        }
    }

    /// 一格的左上角（物理像素）。
    fn origin(&self, bounds: Rect, line: usize, column: usize) -> (f32, f32) {
        (
            bounds.x as f32 + column as f32 * self.cell.0,
            bounds.y as f32 + line as f32 * self.cell.1,
        )
    }

    /// 从 `line` 行 `column` 列起、`width` 格宽、`height` 高的一块，边对齐到整像素：上下两行同色背景（mc 的整屏
    /// 蓝底）接缝处不透出底色。
    fn cells(&self, bounds: Rect, line: usize, column: usize, width: usize, height: f32) -> Rect {
        let (x, y) = self.origin(bounds, line, column);
        let right = x + width as f32 * self.cell.0;
        Rect::new(
            x.round() as i32,
            y.round() as i32,
            (right.round() - x.round()) as i32,
            height.round() as i32,
        )
    }
}

impl TerminalGrid {
    /// 输入法的拼写：从光标那一格起，垫一块和字一样宽的底（盖住底下的字），字下面一道线。
    fn paint_preedit(&self, painter: &mut Painter, cx: &mut PaintCx<'_>, spelled: &str) {
        let bounds = cx.bounds;
        let Some(cursor) = self.text_cursor(bounds) else {
            return;
        };
        let style = FontStyle {
            weight: FontWeight::Regular,
            italic: false,
            monospace: true,
        };
        let line = cx.text.rich_line(&[(spelled, style)], self.font);
        let palette = &cx.theme.palette;
        let width = line.width().ceil() as i32;
        painter.fill_rect(
            Rect::new(cursor.x, cursor.y, width, cursor.height),
            palette.popover,
        );
        let top = cursor.y as f32 + (cursor.height as f32 - line.height()) / 2.0;
        line.draw(painter, cx.text, cursor.x, top.round() as i32, palette.text);
        let stroke = cx.px(STROKE_WIDTH).round().max(1.0) as i32;
        painter.fill_rect(
            Rect::new(cursor.x, cursor.y + cursor.height - stroke, width, stroke),
            palette.text,
        );
    }
}

fn color(color: iced::Color) -> Color {
    Color::rgba(color.r, color.g, color.b, color.a)
}

impl Widget<MainShell> for TerminalGrid {
    fn merge(&mut self, newer_widget: Box<dyn Widget<MainShell>>) -> Change {
        let incoming: TerminalGrid = newer(newer_widget);
        let mut change = Change::NONE;
        if incoming.session != self.session {
            self.selecting = false;
            self.reported = None;
            self.ctrl_link = None;
        }
        match incoming.wants_focus {
            true if !self.has_focus => change |= Change::FOCUS,
            false if self.has_focus => change |= Change::BLUR,
            true | false => {}
        }
        self.session = incoming.session;
        self.term = incoming.term;
        self.palette = incoming.palette;
        self.highlight = incoming.highlight;
        self.wants_focus = incoming.wants_focus;
        self.matches = incoming.matches;
        self.current = incoming.current;
        change | self.repaint()
    }

    fn frame(&self) -> Frame {
        Frame {
            width: tondo_ui::fill(),
            height: tondo_ui::fill(),
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, MainShell>, constraints: Constraints) -> Extent {
        self.cell = (cx.px(cell_width()), cx.px(CELL_HEIGHT));
        let font = cx.font_px(FONT_SIZE);
        if font != self.font {
            self.font = font;
            self.lines.borrow_mut().clear();
        }
        constraints.max
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let bounds = cx.bounds;
        let painted = &self.painted;
        let cell_height = self.cell.1;
        for span in &painted.backgrounds {
            let rect = self.cells(bounds, span.line, span.column, span.width, cell_height);
            painter.fill_rect(rect, color(span.color));
        }
        let stroke = cx.px(STROKE_WIDTH).round().max(1.0);
        for line in &painted.strokes {
            let ys: &[f32] = match line.kind {
                StrokeKind::Underline => &[cell_height - 2.0 * stroke],
                StrokeKind::DoubleUnderline => {
                    &[cell_height - 4.0 * stroke, cell_height - 2.0 * stroke]
                }
                StrokeKind::Strikeout => &[cell_height / 2.0],
            };
            for y in ys {
                let mut rect = self.cells(bounds, line.line, line.column, line.width, stroke);
                rect.y += y.round() as i32;
                painter.fill_rect(rect, color(line.color));
            }
        }
        if let Some(cursor) = painted.cursor {
            let thickness = cx.px(CURSOR_STROKE_WIDTH).round();
            let whole = self.cells(
                bounds,
                cursor.line,
                cursor.column,
                cursor.width,
                cell_height,
            );
            let cursor_color = color(cursor.color);
            match cursor.shape {
                CursorShape::Underline => painter.fill_rect(
                    Rect::new(
                        whole.x,
                        whole.y + whole.height - thickness as i32,
                        whole.width,
                        thickness as i32,
                    ),
                    cursor_color,
                ),
                CursorShape::Beam => painter.fill_rect(
                    Rect::new(whole.x, whole.y, thickness as i32, whole.height),
                    cursor_color,
                ),
                // 拿着键盘时实心的方块已经并进了那一格的颜色，这里只剩空心的。
                CursorShape::Block | CursorShape::HollowBlock => {
                    painter.stroke_rounded_rect(whole, 0.0, stroke, cursor_color);
                }
                CursorShape::Hidden => {}
            }
        }
        let mut shaped = self.lines.borrow_mut();
        let mut kept = HashMap::with_capacity(painted.texts.len());
        for run in &painted.texts {
            let key = (run.content.clone(), run.bold, run.italic);
            let line = shaped.remove(&key).unwrap_or_else(|| {
                let style = FontStyle {
                    weight: match run.bold {
                        true => FontWeight::Bold,
                        false => FontWeight::Regular,
                    },
                    italic: run.italic,
                    monospace: true,
                };
                cx.text
                    .rich_line(&[(run.content.as_str(), style)], self.font)
            });
            let (x, y) = self.origin(bounds, run.line, run.column);
            let top = (y + (cell_height - line.height()) / 2.0).round() as i32;
            // 格宽是状态机按 iced 量的等宽字体定的（列数也按它算），Tondo 挑的等宽字体宽一点窄一点时，一段 ASCII
            // 照字宽排会和格子越错越开：按格子一个字一格放。别的字一个一段，已经落在自己那一格上。
            match run.ascii {
                true => {
                    line.draw_in_cells(painter, cx.text, (x, top), self.cell.0, color(run.color))
                }
                false => line.draw(painter, cx.text, x.round() as i32, top, color(run.color)),
            }
            kept.insert(key, line);
        }
        *shaped = kept;
        drop(shaped);
        if let Some(spelled) = &self.preedit {
            self.paint_preedit(painter, cx, spelled);
        }
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, MainShell>) -> Status {
        match event {
            Event::PointerPressed { x, y, button } => {
                self.pointer = Some((*x, *y));
                self.pressed(cx, (*x, *y), *button);
                // 程序没要鼠标时右键是网格的菜单（包着它的那一层开）。
                match (button, self.reported) {
                    (PointerButton::Secondary, None) => Status::Ignored,
                    _ => Status::Handled,
                }
            }
            Event::PointerReleased { x, y, .. } => {
                self.released(cx, (*x, *y));
                Status::Handled
            }
            Event::PointerMoved { x, y } => {
                self.moved(cx, (*x, *y));
                Status::Ignored
            }
            Event::Hovered(false) => {
                self.pointer = None;
                let change = self.refresh_ctrl_link(cx.bounds());
                cx.invalidate(change);
                Status::Ignored
            }
            Event::Scroll { x, y, delta, .. } => {
                self.scrolled(cx, (*x, *y), *delta);
                Status::Handled
            }
            Event::Modifiers(modifiers) => {
                self.modifiers = *modifiers;
                let change = self.refresh_ctrl_link(cx.bounds());
                cx.invalidate(change);
                Status::Ignored
            }
            Event::Pasted(Transfer::Text(text)) => {
                if let Some(session) = self.session(cx) {
                    session.paste(text.as_bytes());
                }
                Status::Handled
            }
            // 粘贴（Ctrl+Shift+V）：剪贴板要控件自己读，读到了是上面的 `Pasted`。别的键不用掉，交给状态机按终端的
            // 规矩打进去。
            Event::Key(input)
                if input.modifiers.ctrl
                    && input.modifiers.shift
                    && input
                        .text
                        .as_deref()
                        .is_some_and(|text| text.eq_ignore_ascii_case("v")) =>
            {
                cx.paste(TEXT);
                Status::Handled
            }
            Event::Ime(ImeInput::Commit(text)) => {
                if let Some(session) = self.session(cx) {
                    session.type_input(text.as_bytes());
                }
                Status::Handled
            }
            Event::Ime(ImeInput::Preedit(preedit)) => {
                let spelled = preedit
                    .as_ref()
                    .map(|preedit| preedit.text.clone())
                    .filter(|text| !text.is_empty());
                if spelled != self.preedit {
                    self.preedit = spelled;
                    cx.invalidate(Change::PAINT);
                }
                Status::Handled
            }
            Event::Focused(focused) => {
                self.has_focus = *focused;
                // 别的控件拿走了焦点（点了文件区、地址栏）：键不再归终端。描述自己不要焦点了（开始改名）的不算。
                if !focused && self.wants_focus {
                    cx.update(|shell| {
                        shell.dispatch(Message::TerminalPanel(TerminalPanelMessage::GridBlurred));
                    });
                }
                Status::Ignored
            }
            _ => Status::Ignored,
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn wants_focus(&self) -> bool {
        self.wants_focus
    }

    /// 输入法的候选框贴着光标那一格。
    fn text_cursor(&self, bounds: Rect) -> Option<Rect> {
        let term = self.term.lock();
        let point = term.grid().cursor.point;
        let line = (point.line.0 + term.grid().display_offset() as i32).max(0) as usize;
        Some(self.cells(bounds, line, point.column.0, 1, self.cell.1))
    }

    fn pointer_shape(&self) -> PointerShape {
        match (
            &self.ctrl_link,
            self.term.lock().mode().intersects(TermMode::MOUSE_MODE),
        ) {
            (Some(_), _) => PointerShape::Pointer,
            (None, true) => PointerShape::Default,
            (None, false) => PointerShape::Text,
        }
    }
}
