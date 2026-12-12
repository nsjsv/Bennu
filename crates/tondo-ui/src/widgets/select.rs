//! 下拉框：点开一个浮在上面的菜单选一项。菜单开着时在外面按指针或按 Esc 收起。

use std::rc::Rc;

use tondo::{FontWeight, Painter, PointerButton, Rect, Spring, SpringParams, TextLine};

use super::icon::{draw_icon, Icon};
use super::press::Pressable;
use crate::element::Element;
use crate::units::{Constraints, Extent, Frame, Length};
use crate::widget::{
    newer, Animation, Change, Children, Event, EventCx, Layer, LayoutCx, PaintCx, Slot, Status,
    Widget,
};

const FIELD_HEIGHT: f32 = 40.0;
/// 框里文字离左边、箭头离右边多远（逻辑像素）。
const FIELD_PADDING: f32 = 14.0;
const CHEVRON: f32 = 18.0;
const ITEM_HEIGHT: f32 = 36.0;
const MENU_PADDING: f32 = 6.0;
/// 菜单项里字离左边多远，勾离右边多远。
const ITEM_TEXT_INSET: f32 = 12.0;
const ITEM_CHECK_INSET: f32 = 10.0;
const MENU_SHADOW_SIGMA: f32 = 12.0;
const MENU_SHADOW_OFFSET: f32 = 4.0;
/// 打开时菜单从上面落下来多远。
const MENU_DROP: f32 = 6.0;

type SelectAction<S> = Rc<dyn Fn(&mut S, usize)>;

pub struct Select<S: 'static> {
    options: Vec<String>,
    selected: usize,
    action: Option<SelectAction<S>>,
    frame: Frame,
    /// 框里显示的那一项，排好的字。
    shaped: Option<(f32, TextLine)>,
    pressable: Pressable,
    open: bool,
    /// 菜单显出来几成，0..=1。
    shown: Spring,
    painted_shown: u8,
    /// 指针下面是菜单的第几项。
    hovered: Option<usize>,
}

/// `select(["名称", "大小", "修改时间"], 0)`：点开菜单选一项。
pub fn select<S: 'static, L: Into<String>>(
    options: impl IntoIterator<Item = L>,
    selected: usize,
) -> Select<S> {
    Select {
        options: options.into_iter().map(Into::into).collect(),
        selected,
        action: None,
        frame: Frame::default(),
        shaped: None,
        pressable: Pressable::new(),
        open: false,
        shown: Spring::new(0.0, SpringParams::FADE),
        painted_shown: 0,
        hovered: None,
    }
}

impl<S: 'static> Select<S> {
    /// 选了某一项时做什么，参数是第几项。
    pub fn on_select(mut self, action: impl Fn(&mut S, usize) + 'static) -> Self {
        self.action = Some(Rc::new(action));
        self
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.frame.width = width.into();
        self
    }

    fn menu_visible(&self) -> bool {
        self.open || self.painted_shown > 0
    }

    fn menu(&self) -> Element<S> {
        Element::new(Menu {
            options: self.options.clone(),
            selected: self.selected,
            hovered: self.hovered,
            shown: self.painted_shown,
            shaped: None,
        })
    }

    fn set_open(&mut self, open: bool, cx: &mut EventCx<'_, S>) {
        self.open = open;
        self.hovered = None;
        self.shown.set_target(f64::from(u8::from(open)));
        cx.invalidate(Change::LAYOUT);
    }

    /// 菜单里 `y` 那一行是第几项。
    fn item_at(&self, menu: Rect, y: f64, scale: f32) -> Option<usize> {
        let top = f64::from(menu.y) + f64::from(MENU_PADDING * scale);
        let row = ((y - top) / f64::from(ITEM_HEIGHT * scale)).floor();
        (row >= 0.0 && (row as usize) < self.options.len()).then_some(row as usize)
    }
}

impl<S: 'static> Widget<S> for Select<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Select<S> = newer(newer_widget);
        let mut change = Change::layout_if(&self.frame, &incoming.frame);
        if self.options != incoming.options || self.selected != incoming.selected {
            self.shaped = None;
            change |= Change::LAYOUT | Change::PAINT;
        }
        self.options = incoming.options;
        self.selected = incoming.selected;
        self.action = incoming.action;
        self.frame = incoming.frame;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        Children::New(if self.menu_visible() {
            vec![self.menu()]
        } else {
            Vec::new()
        })
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let size = cx.theme().body * cx.scale();
        if self
            .shaped
            .as_ref()
            .is_none_or(|(shaped_at, _)| *shaped_at != size)
        {
            let value = self.options.get(self.selected).map_or("", String::as_str);
            self.shaped = Some((size, cx.text().line(value, size, FontWeight::Regular)));
        }
        let value = self
            .shaped
            .as_ref()
            .map_or(0.0, |(_, line)| line.width().ceil());
        let content = Extent::new(
            value + cx.px(2.0 * FIELD_PADDING + CHEVRON + 8.0),
            cx.px(FIELD_HEIGHT),
        );
        // 菜单开着、正在收起时在，收完了拿掉。
        match (self.menu_visible(), cx.floats().first().copied()) {
            (true, Some(menu)) => cx.update_child(menu, self.menu()),
            (true, None) => cx.set_children(vec![Slot::New(self.menu())]),
            (false, Some(_)) => cx.set_children(Vec::new()),
            (false, None) => {}
        }
        constraints.fit(self.frame, content, cx.scale())
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let (bounds, palette) = (cx.bounds, &cx.theme.palette);
        let radius = cx.px(cx.theme.radius.control);
        // 框比按钮大得多，缩一半的幅度就看得出按下了。
        let scale = 1.0 - (1.0 - self.pressable.scale()) * 0.5;
        painter.fill_rounded_rect_scaled(bounds, radius, scale, palette.high);
        let layer = 0.05 * self.pressable.hover_amount() + 0.05 * self.pressable.press_amount();
        if layer > 0.0 {
            painter.fill_rounded_rect_scaled(bounds, radius, scale, palette.state_layer(layer));
        }
        if let Some((_, line)) = &self.shaped {
            let y = bounds.y + ((bounds.height as f32 - line.height()) / 2.0).round() as i32;
            line.draw(
                painter,
                cx.text,
                bounds.x + cx.px(FIELD_PADDING).round() as i32,
                y,
                palette.text,
            );
        }
        let icon = cx.px(CHEVRON).round() as i32;
        let x = bounds.right() - cx.px(12.0).round() as i32 - icon;
        draw_icon(
            painter,
            Icon::ChevronDown,
            Rect::new(x, bounds.y + (bounds.height - icon) / 2, icon, icon),
            palette.muted,
        );
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        let Some(action) = self.action.clone() else {
            return Status::Ignored;
        };
        let menu = cx.child_bounds(0).filter(|_| self.open);
        match *event {
            Event::PointerPressed {
                x,
                y,
                button: PointerButton::Primary,
            } => match menu.filter(|menu| menu.contains(x, y)) {
                Some(menu) => {
                    if let Some(item) = self.item_at(menu, y, cx.scale()) {
                        if item != self.selected {
                            cx.update(|app| action(app, item));
                        }
                        self.set_open(false, cx);
                    }
                    Status::Handled
                }
                None => {
                    self.pressable.press();
                    cx.capture_pointer();
                    Status::Handled
                }
            },
            Event::PointerReleased {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                if self.pressable.release() && cx.bounds().contains(x, y) {
                    let open = !self.open;
                    self.set_open(open, cx);
                }
                Status::Handled
            }
            Event::PointerMoved { y, x } => {
                let hovered = menu
                    .filter(|menu| menu.contains(x, y))
                    .and_then(|menu| self.item_at(menu, y, cx.scale()));
                if hovered != self.hovered {
                    self.hovered = hovered;
                    cx.invalidate(Change::LAYOUT);
                }
                Status::Ignored
            }
            Event::Hovered(inside) => {
                self.pressable.hover(inside);
                if !inside && self.hovered.take().is_some() {
                    cx.invalidate(Change::LAYOUT);
                }
                Status::Ignored
            }
            Event::Dismiss => {
                self.set_open(false, cx);
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let pressed = self.pressable.animate(seconds);
        self.shown.step(seconds);
        let shown = (self.shown.value().clamp(0.0, 1.0) * 255.0).round() as u8;
        // 菜单的样子在排版时交给它。
        let change = pressed.change | Change::layout_if(&self.painted_shown, &shown);
        self.painted_shown = shown;
        Animation {
            change,
            running: pressed.running || !self.shown.is_settled(),
            ..Animation::IDLE
        }
    }
}

crate::into_element!(generic Select);

/// 下拉框的菜单。开合、悬停都由下拉框定好交过来，自己只管画。
struct Menu {
    options: Vec<String>,
    selected: usize,
    hovered: Option<usize>,
    shown: u8,
    shaped: Option<(f32, Vec<TextLine>)>,
}

impl<S: 'static> Widget<S> for Menu {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Menu = newer(newer_widget);
        let mut change = Change::paint_if(
            &(self.selected, self.hovered, self.shown),
            &(incoming.selected, incoming.hovered, incoming.shown),
        );
        if self.options != incoming.options {
            self.shaped = None;
            change |= Change::LAYOUT | Change::PAINT;
        }
        self.options = incoming.options;
        self.selected = incoming.selected;
        self.hovered = incoming.hovered;
        self.shown = incoming.shown;
        change
    }

    fn layer(&self) -> Option<Layer> {
        Some(Layer::Menu)
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let size = cx.theme().body * cx.scale();
        if self
            .shaped
            .as_ref()
            .is_none_or(|(shaped_at, _)| *shaped_at != size)
        {
            let text = cx.text();
            let lines = self
                .options
                .iter()
                .map(|option| text.line(option, size, FontWeight::Regular))
                .collect();
            self.shaped = Some((size, lines));
        }
        let widest = self.shaped.as_ref().map_or(0.0, |(_, lines)| {
            lines.iter().map(TextLine::width).fold(0.0, f32::max)
        });
        let chrome = 2.0 * MENU_PADDING + ITEM_TEXT_INSET + 12.0 + CHEVRON + ITEM_CHECK_INSET;
        let height = 2.0 * MENU_PADDING + ITEM_HEIGHT * self.options.len() as f32;
        constraints.fit(
            Frame::default(),
            Extent::new(widest.ceil() + cx.px(chrome), cx.px(height)),
            cx.scale(),
        )
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        if self.shown == 0 {
            return;
        }
        let palette = &cx.theme.palette;
        let alpha = f32::from(self.shown) / 255.0;
        // 从下拉框底下轻轻落下来。
        let rect = cx
            .bounds
            .translate(0, (-(1.0 - alpha) * cx.px(MENU_DROP)).round() as i32);
        let radius = cx.px(cx.theme.radius.popover);
        let shadow = palette.shadow.with_alpha(palette.shadow.a * alpha);
        painter.draw_shadow(
            rect.translate(0, cx.px(MENU_SHADOW_OFFSET).round() as i32),
            radius,
            cx.px(MENU_SHADOW_SIGMA),
            shadow,
        );
        painter.fill_rounded_rect(rect, radius, palette.popover.with_alpha(alpha));
        let Some((_, lines)) = &self.shaped else {
            return;
        };
        let item_height = cx.px(ITEM_HEIGHT).round() as i32;
        let padding = cx.px(MENU_PADDING).round() as i32;
        for (index, line) in lines.iter().enumerate() {
            let item = Rect::new(
                rect.x + padding,
                rect.y + padding + index as i32 * item_height,
                rect.width - 2 * padding,
                item_height,
            );
            if self.hovered == Some(index) {
                painter.fill_rounded_rect(
                    item,
                    cx.px(cx.theme.radius.inner),
                    palette.state_layer(0.07 * alpha),
                );
            }
            let y = item.y + ((item.height as f32 - line.height()) / 2.0).round() as i32;
            line.draw(
                painter,
                cx.text,
                item.x + cx.px(ITEM_TEXT_INSET).round() as i32,
                y,
                palette.text.with_alpha(alpha),
            );
            if index == self.selected {
                let icon = cx.px(CHEVRON).round() as i32;
                let x = item.right() - cx.px(ITEM_CHECK_INSET).round() as i32 - icon;
                draw_icon(
                    painter,
                    Icon::Check,
                    Rect::new(x, item.y + (item.height - icon) / 2, icon, icon),
                    palette.accent.with_alpha(alpha),
                );
            }
        }
    }

    fn reach(&self) -> f32 {
        3.0 * MENU_SHADOW_SIGMA + MENU_SHADOW_OFFSET + 1.0
    }
}

crate::into_element!(Menu);
