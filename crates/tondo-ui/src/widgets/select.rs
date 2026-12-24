//! 下拉框：点开一个菜单选一项（菜单是自己一块弹出的面，见 [`super::menu`]）。

use std::rc::Rc;

use tondo::accesskit::{Action, Node, Role};
use tondo::{FontWeight, Painter, PointerButton, PointerShape, PopupSide, Rect, TextLine};

use super::icon::{draw_icon, Icon};
use super::menu::options_panel;
use super::menu_item::menu_item;
use super::press::{hand, Pressable, PRESS_REACH};
use crate::element::Element;
use crate::glow::Spot;
use crate::theme::Theme;
use crate::units::{Constraints, Extent, Frame, Length};
use crate::widget::{
    newer, AccessCx, Anchor, Animation, Change, Children, Event, EventCx, LayoutCx, PaintCx,
    Pressed, Status, Widget,
};

const FIELD_HEIGHT: f32 = 40.0;
/// 框里文字离左边、箭头离右边多远（逻辑像素）。
const FIELD_PADDING: f32 = 14.0;
const CHEVRON: f32 = 18.0;

type SelectAction<S> = Rc<dyn Fn(&mut S, usize)>;

pub struct Select<S: 'static> {
    options: Vec<String>,
    selected: usize,
    action: Option<SelectAction<S>>,
    frame: Frame,
    /// 框里显示的那一项，排好的字。
    shaped: Option<(f32, TextLine)>,
    pressable: Pressable,
    open: Option<Opened>,
}

/// 菜单开着，怎么开的：指针按开的记着在哪按的（菜单的高光从那里出来），键盘开的从框那里出来。
#[derive(Clone, Copy, Debug)]
enum Opened {
    At(f64, f64),
    ByKeys,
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
        open: None,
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

    /// 开着时的菜单：每个选项一行，选中的打勾，至少和框一样宽；项多时在菜单里滚。
    fn menu(&self) -> Option<Element<S>> {
        let opened = self.open?;
        let action = self.action.clone()?;
        let items = self
            .options
            .iter()
            .enumerate()
            .map(|(index, option)| {
                let action = Rc::clone(&action);
                menu_item(option.as_str())
                    .checked(index == self.selected)
                    .on_press(move |app: &mut S| action(app, index))
            })
            .collect();
        let anchor = Anchor {
            area: None,
            side: PopupSide::Below,
        };
        let launch = match opened {
            Opened::At(x, y) => Some((x, y)),
            Opened::ByKeys => None,
        };
        Some(options_panel(items, anchor, launch))
    }
}

impl<S: 'static> Widget<S> for Select<S> {
    /// 选项在点开的菜单里（那是菜单自己的几块）。
    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<Node> {
        let mut node = Node::new(Role::ComboBox);
        if let Some(chosen) = self.options.get(self.selected) {
            node.set_value(chosen.as_str());
        }
        node.set_expanded(self.open.is_some());
        match self.action {
            Some(_) => node.add_action(Action::Click),
            None => node.set_disabled(),
        }
        Some(node)
    }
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
        Children::New(self.menu().into_iter().collect())
    }

    fn reach(&self) -> f32 {
        PRESS_REACH
    }

    fn hover_spot(&self, bounds: Rect, scale: f32, theme: &Theme) -> Option<Spot> {
        self.action
            .as_ref()
            .map(|_| Spot::wrapping(bounds, theme.radius.control * scale, scale))
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let size = cx.font_px(cx.theme().text.body);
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
        cx.set_float(self.menu());
        constraints.fit(self.frame, content, cx.scale())
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let (bounds, palette) = (cx.bounds, &cx.theme.palette);
        let radius = cx.px(cx.theme.radius.control);
        // 框比按钮大得多，缩一半的幅度就看得出按下了。
        let half = 1.0 - (1.0 - self.pressable.scale(bounds, cx.scale)) * 0.5;
        let scale = (half, half);
        painter.fill_rounded_rect_scaled(bounds, radius, scale, palette.high);
        // 窗口的悬停底包着它时自己不再变亮，按下的那一层照画。
        let hover = match cx.glow_covers_hover() {
            true => 0.0,
            false => self.pressable.hover_amount(),
        };
        let layer = 0.05 * hover + 0.05 * self.pressable.press_amount();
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
        let frame = Rect::new(x, bounds.y + (bounds.height - icon) / 2, icon, icon);
        draw_icon(painter, &Icon::ChevronDown, frame, palette.muted);
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        if self.action.is_none() {
            return Status::Ignored;
        }
        match *event {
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
                if self.pressable.release() && cx.bounds().contains(x, y) {
                    self.open = match self.open {
                        Some(_) => None,
                        None => Some(Opened::At(x, y)),
                    };
                    cx.invalidate(Change::LAYOUT);
                }
                Status::Handled
            }
            Event::Hovered(inside) => {
                self.pressable.hover(inside);
                Status::Ignored
            }
            Event::ShowFocus(shown) => {
                self.pressable.show_focus(shown);
                Status::Ignored
            }
            Event::Activate(Pressed::Itself) => {
                self.pressable.tap();
                self.open = match self.open {
                    Some(_) => None,
                    None => Some(Opened::ByKeys),
                };
                cx.invalidate(Change::LAYOUT);
                Status::Handled
            }
            Event::Dismiss => {
                self.open = None;
                cx.invalidate(Change::LAYOUT);
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.pressable.animate(seconds)
    }

    fn pointer_shape(&self) -> PointerShape {
        hand(self.action.is_some())
    }

    fn focusable(&self) -> bool {
        self.action.is_some()
    }
}

crate::into_element!(generic Select);
