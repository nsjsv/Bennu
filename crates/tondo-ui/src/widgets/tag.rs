//! 能删的小块（预览里的一个后缀、文件上的一个标签）：圆的淡灰底、小字，前面可以有一个颜色点，后面一个 ×。点 × 的范围是 × 那一头整个高、24 宽，不只图标那
//! 12 像素；悬停只在 × 外面垫一个小圆（窗口那一块悬停底），不包整块：能点的只有它。Tab 停在 × 上，空格、回车、
//! Delete、Backspace 删。删掉以后后面的滑过来、加的淡入，由装它们的 [`crate::wrap`] 管。

use std::rc::Rc;

use tondo::{accesskit, FontWeight, Key, Painter, PointerButton, PointerShape, Rect, TextLine};

use super::choice::Dot;
use super::icon::{draw_icon, Icon};
use super::press::{hand, Pressable};
use crate::element::Element;
use crate::glow::Spot;
use crate::theme::Theme;
use crate::units::{Constraints, Extent};
use crate::widget::{
    newer, AccessCx, Animation, Change, Event, EventCx, LayoutCx, PaintCx, Pressed, Status, Widget,
};

/// 字离左边多远、和 × 那一头隔多远、× 那一头多宽、离右边多远、整块多高（逻辑像素）。
pub(super) const LEADING: f32 = 12.0;
const SPACING: f32 = 2.0;
pub(super) const MARK_WIDTH: f32 = 24.0;
const TRAILING: f32 = 2.0;
const HEIGHT: f32 = 26.0;
/// 颜色点多大、离左边和字多远（逻辑像素）。
const DOT: f32 = 8.0;
const DOT_LEADING: f32 = 9.0;
const DOT_GAP: f32 = 6.0;
/// 有颜色点时字离左边多远。
pub(super) const DOT_INSET: f32 = DOT_LEADING + DOT + DOT_GAP;
/// × 多大、悬停时垫的小圆多大（逻辑像素）。
const MARK: f32 = 12.0;
const MARK_HALO: f32 = 20.0;

pub(super) type Action<S> = Rc<dyn Fn(&mut S)>;

/// 还没交给树的能删的小块。
pub struct Tag<S: 'static> {
    label: String,
    dot: Option<Dot>,
    on_remove: Option<Action<S>>,
}

/// 写着 `label` 的一块，`.on_remove(…)` 给了才有 ×。
pub fn tag<S: 'static>(label: impl Into<String>) -> Tag<S> {
    Tag {
        label: label.into(),
        dot: None,
        on_remove: None,
    }
}

impl<S: 'static> Tag<S> {
    /// 字前面一个颜色点。
    pub fn dot(mut self, dot: Dot) -> Self {
        self.dot = Some(dot);
        self
    }

    /// 点 × 时做什么：应用把它删掉。
    pub fn on_remove(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_remove = Some(Rc::new(action));
        self
    }
}

impl<S: 'static> From<Tag<S>> for Element<S> {
    fn from(tag: Tag<S>) -> Self {
        let children = tag
            .on_remove
            .map(|action| mark(tag.label.clone(), action))
            .into_iter()
            .collect();
        Element::with_children(
            TagBody {
                label: tag.label,
                dot: tag.dot,
                shaped: None,
                text_width: 0.0,
            },
            children,
        )
    }
}

/// 底和字；× 是子控件。
pub(crate) struct TagBody {
    label: String,
    dot: Option<Dot>,
    shaped: Option<(f32, TextLine)>,
    /// 名字占多宽（物理像素），放不下时比 `shaped` 窄。
    text_width: f32,
}

impl TagBody {
    /// 字离左边多远（逻辑像素）。
    fn leading(&self) -> f32 {
        match self.dot {
            Some(_) => DOT_INSET,
            None => LEADING,
        }
    }
}

impl<S: 'static> Widget<S> for TagBody {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: TagBody = newer(newer_widget);
        let recolored = Change::layout_if(&self.dot.is_some(), &incoming.dot.is_some())
            | Change::paint_if(&self.dot, &incoming.dot);
        self.dot = incoming.dot;
        if incoming.label == self.label {
            return recolored;
        }
        self.label = incoming.label;
        self.shaped = None;
        Change::LAYOUT | Change::PAINT
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let size = cx.font_px(cx.theme().text.caption);
        if self.shaped.as_ref().is_none_or(|(at, _)| *at != size) {
            let line = cx.text().line(&self.label, size, FontWeight::Regular);
            self.shaped = Some((size, line));
        }
        let mark = cx.children().first().copied();
        let after = match mark {
            Some(_) => cx.px(SPACING + MARK_WIDTH + TRAILING),
            None => cx.px(LEADING),
        };
        // 一行放不下的名字截断，× 留在里面。
        let room = (constraints.max.width - cx.px(self.leading()) - after).max(0.0);
        let text = self.shaped.as_ref().expect("刚排好").1.width().ceil();
        self.text_width = text.min(room.floor());
        let height = cx.px(HEIGHT).round();
        let mut width = cx.px(self.leading()) + self.text_width;
        if let Some(mark) = mark {
            let (x, mark_width) = ((width + cx.px(SPACING)).round(), cx.px(MARK_WIDTH).round());
            cx.measure(mark, Constraints::tight(mark_width, height));
            cx.place(mark, x, 0.0);
            width = x + mark_width + cx.px(TRAILING);
        } else {
            width += cx.px(LEADING);
        }
        constraints.fit(
            crate::units::Frame::default(),
            Extent::new(width.round(), height),
            cx.scale(),
        )
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        if let Some((_, line)) = &self.shaped {
            let text_end = cx.px(self.leading()).round() as i32 + self.text_width as i32;
            let width = text_end + cx.px(LEADING).ceil() as i32;
            paint_block(painter, cx, cx.bounds, self.dot, line, width);
        }
    }
}

/// 一块的底、颜色点、名字。名字和右边的留白一共到 `width`（物理像素）为止，长了截断。
pub(super) fn paint_block(
    painter: &mut Painter,
    cx: &mut PaintCx<'_>,
    block: Rect,
    dot: Option<Dot>,
    line: &TextLine,
    width: i32,
) {
    let palette = &cx.theme.palette;
    painter.fill_rounded_rect(block, block.height as f32 / 2.0, palette.high);
    let leading = match dot {
        Some(dot) => {
            let center = (
                block.x as f32 + cx.px(DOT_LEADING + DOT / 2.0),
                block.y as f32 + block.height as f32 / 2.0,
            );
            painter.fill_circle(center, cx.px(DOT / 2.0), dot.color(palette));
            DOT_INSET
        }
        None => LEADING,
    };
    let leading = cx.px(leading).round() as i32;
    let y = block.y + ((block.height as f32 - line.height()) / 2.0).round() as i32;
    let room = width - leading - cx.px(LEADING).floor() as i32;
    line.draw_fitted(painter, cx.text, block.x + leading, y, room, palette.text);
}

/// 拿掉 `label` 的 ×（小块后面、停靠栏的面板头上）：给它的地方整个能点。
pub(super) fn mark<S: 'static>(label: String, action: Action<S>) -> Element<S> {
    Element::new(Mark {
        label,
        name: String::new(),
        action,
        pressable: Pressable::new(),
    })
}

/// 后面的 ×：整个那一头能点，悬停、键盘焦点时外面垫一个小圆。
pub(crate) struct Mark<S: 'static> {
    label: String,
    /// 读屏念的「Remove txt」（[`crate::Labels::remove`]）。
    name: String,
    action: Action<S>,
    pressable: Pressable,
}

impl<S: 'static> Mark<S> {
    /// × 外面那个小圆（物理像素）。
    fn halo(bounds: Rect, scale: f32) -> Rect {
        let side = (MARK_HALO * scale).round() as i32;
        Rect::new(
            bounds.x + (bounds.width - side) / 2,
            bounds.y + (bounds.height - side) / 2,
            side,
            side,
        )
    }
}

impl<S: 'static> Widget<S> for Mark<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Mark<S> = newer(newer_widget);
        let change = Change::layout_if(&self.label, &incoming.label);
        self.label = incoming.label;
        self.action = incoming.action;
        change
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        self.name = format!("{} {}", cx.shared.labels.remove, self.label);
        constraints.min
    }

    fn hover_spot(&self, bounds: Rect, scale: f32, _theme: &Theme) -> Option<Spot> {
        Some(Spot::filling(
            Self::halo(bounds, scale),
            MARK_HALO / 2.0,
            scale,
        ))
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let palette = &cx.theme.palette;
        let halo = Self::halo(cx.bounds, cx.scale);
        let scale = self.pressable.scale(halo, cx.scale);
        // 窗口那一块悬停底垫着时不再自己画悬停的底，按下的那一层照画。
        let hover = match cx.glow_covers_hover() {
            true => 0.0,
            false => self.pressable.hover_amount(),
        };
        let layer = palette.state_layer(0.08 * hover + 0.08 * self.pressable.press_amount());
        if layer.a > 0.0 {
            painter.fill_rounded_rect_scaled(halo, halo.width as f32 / 2.0, (scale, scale), layer);
        }
        let side = cx.px(MARK).round() as i32;
        let frame = Rect::new(
            cx.bounds.x + (cx.bounds.width - side) / 2,
            cx.bounds.y + (cx.bounds.height - side) / 2,
            side,
            side,
        );
        let color = palette
            .muted
            .mix(palette.text, self.pressable.hover_amount());
        draw_icon(painter, &Icon::Close, frame, color);
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        let action = Rc::clone(&self.action);
        match event {
            Event::PointerPressed {
                button: PointerButton::Primary,
                ..
            } => {
                self.pressable.press();
                cx.capture_pointer();
                Status::Handled
            }
            Event::PointerReleased {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                if self.pressable.release() && cx.bounds().contains(*x, *y) {
                    cx.update(|app| action(app));
                }
                Status::Handled
            }
            Event::Key(input) if matches!(input.key, Key::Delete | Key::Backspace) => {
                self.pressable.tap();
                cx.update(|app| action(app));
                Status::Handled
            }
            Event::Activate(Pressed::Itself) => {
                self.pressable.tap();
                cx.update(|app| action(app));
                Status::Handled
            }
            Event::Hovered(inside) => {
                self.pressable.hover(*inside);
                Status::Ignored
            }
            Event::ShowFocus(shown) => {
                self.pressable.show_focus(*shown);
                Status::Ignored
            }
            _ => Status::Ignored,
        }
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.pressable.animate(seconds)
    }

    fn pointer_shape(&self) -> PointerShape {
        hand(true)
    }

    fn focusable(&self) -> bool {
        true
    }

    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<accesskit::Node> {
        let mut node = accesskit::Node::new(accesskit::Role::Button);
        node.set_label(self.name.as_str());
        node.add_action(accesskit::Action::Click);
        Some(node)
    }
}
