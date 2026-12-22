//! 输入框下面贴着的一列建议（地址栏的路径补全）：和输入框一样宽，盖在下面的东西上（在窗口里，不另开一块面），
//! 键盘一直在输入框里。太长的从中间省略，两头都看得到。应用说哪条是选着的（上下键挑的，垫着强调色的淡底）；指针下的那条垫着和菜单一样的
//! 高亮，点一条交给应用。

use std::rc::Rc;

use tondo::accesskit::{self, Node, Role};
use tondo::{
    FontWeight, Painter, PointerButton, PointerShape, Rect, Spring, SpringParams, TextLine,
};

use super::content::Content;
use super::press::hand;
use crate::element::Element;
use crate::glow::{Glow, Look, Parking, Spot};
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{
    access_rect, newer, AccessCx, Animation, Change, Children, Event, EventCx, Layer, LayoutCx,
    PaintCx, Pressed, Status, Widget,
};

/// 尺寸（逻辑像素）。
const ROW_HEIGHT: f32 = 32.0;
const PADDING: f32 = 4.0;
const TEXT_INSET: f32 = 10.0;
const SHADOW_SIGMA: f32 = 12.0;
const SHADOW_OFFSET: f32 = 4.0;

type PickAction<S> = Rc<dyn Fn(&mut S, usize)>;
type FooterAction<S> = Rc<dyn Fn(&mut S)>;

pub struct Suggestions<S: 'static> {
    /// 输入框。
    field: Content<S>,
    rows: Rc<[String]>,
    chosen: Option<usize>,
    on_pick: Option<PickAction<S>>,
    /// 条目右边拿掉它的叉：读屏软件念它叫什么、点了做什么。
    remove: Option<(Rc<str>, PickAction<S>)>,
    /// 末尾那一条：不是建议，是对整列做的事（全部清掉）。
    footer: Option<(Rc<str>, FooterAction<S>)>,
}

/// 给输入框 `field` 下面挂一列建议 `rows`；没有建议时什么都不挂。
pub fn suggestions<S: 'static>(
    field: impl Into<Element<S>>,
    rows: impl IntoIterator<Item = impl Into<String>>,
) -> Suggestions<S> {
    Suggestions {
        field: Content::new(field),
        rows: rows.into_iter().map(Into::into).collect(),
        chosen: None,
        on_pick: None,
        remove: None,
        footer: None,
    }
}

impl<S: 'static> Suggestions<S> {
    /// 选着的是第几条（上下键挑的）。
    pub fn chosen(mut self, chosen: Option<usize>) -> Self {
        self.chosen = chosen;
        self
    }

    /// 点了第几条。
    pub fn on_pick(mut self, action: impl Fn(&mut S, usize) + 'static) -> Self {
        self.on_pick = Some(Rc::new(action));
        self
    }

    /// 每一条右边带一个叉，点叉交回是第几条。
    pub fn on_remove(
        mut self,
        label: impl Into<Rc<str>>,
        action: impl Fn(&mut S, usize) + 'static,
    ) -> Self {
        self.remove = Some((label.into(), Rc::new(action)));
        self
    }

    /// 列的末尾再接一条，点它做 `action`。
    pub fn footer(mut self, label: impl Into<Rc<str>>, action: impl Fn(&mut S) + 'static) -> Self {
        self.footer = Some((label.into(), Rc::new(action)));
        self
    }

    fn list(&self) -> Option<Element<S>> {
        (!self.rows.is_empty()).then(|| {
            let footer = self.footer.as_ref().map(|(label, _)| label.to_string());
            Element::new(SuggestionList {
                rows: self.rows.iter().cloned().chain(footer).collect(),
                entries: self.rows.len(),
                remove: self.remove.clone(),
                footer: self.footer.clone(),
                cross: None,
                chosen: self.chosen,
                on_pick: self.on_pick.clone(),
                shaped: None,
                width: 0,
                row_radius: 0.0,
                hovered: None,
                glow: Glow::new(),
                painted_glow: None,
                shown: Spring::new(0.0, SpringParams::FADE),
                painted_shown: 0,
            })
        })
    }
}

impl<S: 'static> Widget<S> for Suggestions<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Suggestions<S> = newer(newer_widget);
        self.field = incoming.field;
        self.rows = incoming.rows;
        self.chosen = incoming.chosen;
        self.on_pick = incoming.on_pick;
        self.remove = incoming.remove;
        self.footer = incoming.footer;
        // 输入框、那一列都是子控件，各自看换了什么；自己不画。
        Change::NONE
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let field = self.field.take();
        Children::New(std::iter::once(field).chain(self.list()).collect())
    }

    fn frame(&self) -> Frame {
        self.field.frame()
    }

    fn paints(&self) -> bool {
        false
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let field = cx.children()[0];
        let size = cx.measure(field, constraints);
        cx.place(field, 0.0, 0.0);
        size
    }
}

crate::into_element!(generic Suggestions);

/// 那一列本身：圆角的浮起一块，一行一条，自己画（几条建议不值得每条一个控件）。
pub(crate) struct SuggestionList<S> {
    /// 画出来的每一条：建议，末尾可能还有一条脚注。
    rows: Rc<[String]>,
    /// 前面几条是建议。
    entries: usize,
    chosen: Option<usize>,
    on_pick: Option<PickAction<S>>,
    remove: Option<(Rc<str>, PickAction<S>)>,
    footer: Option<(Rc<str>, FooterAction<S>)>,
    /// 排好的叉。
    cross: Option<TextLine>,
    /// 排好的每一条（按字号）。
    shaped: Option<(f32, Vec<TextLine>)>,
    /// 上次排出来多宽、行的圆角（物理像素）。
    width: i32,
    row_radius: f32,
    /// 指针在哪一条上。
    hovered: Option<usize>,
    glow: Glow<usize>,
    painted_glow: Option<Look>,
    /// 出来时淡入。
    shown: Spring,
    painted_shown: u8,
}

impl<S: 'static> SuggestionList<S> {
    /// 第 `index` 条占的那一块（物理像素，从这一列左上角起）。
    fn row(&self, index: usize, scale: f32) -> Rect {
        let px = |logical: f32| (logical * scale).round() as i32;
        let top = px(PADDING + index as f32 * ROW_HEIGHT);
        Rect::new(
            px(PADDING),
            top,
            self.width - 2 * px(PADDING),
            px(PADDING + (index + 1) as f32 * ROW_HEIGHT) - top,
        )
    }

    /// 第 `index` 条右边叉占的那一块；没有叉是 `None`。
    fn cross_area(&self, index: usize, scale: f32) -> Option<Rect> {
        let row = self.row(index, scale);
        let side = row.height.min(row.width);
        (self.remove.is_some() && index < self.entries)
            .then(|| Rect::new(row.x + row.width - side, row.y, side, row.height))
    }

    /// 在 `at`（窗口坐标）按下第 `row` 条：叉拿掉它，脚注做它的事，别处挑它。
    fn press(&self, row: usize, at: (f64, f64), cx: &mut EventCx<'_, S>) {
        let bounds = cx.bounds();
        let on_cross = self
            .cross_area(row, cx.scale())
            .is_some_and(|area| area.translate(bounds.x, bounds.y).contains(at.0, at.1));
        match (&self.remove, on_cross) {
            (Some((_, remove)), true) => {
                let remove = Rc::clone(remove);
                cx.update(move |app| remove(app, row));
            }
            _ => self.choose(row, cx),
        }
    }

    fn choose(&self, row: usize, cx: &mut EventCx<'_, S>) {
        match &self.footer {
            Some((_, footer)) if row == self.entries => {
                let footer = Rc::clone(footer);
                cx.update(move |app| footer(app));
            }
            _ => {
                if let Some(pick) = self.on_pick.clone() {
                    cx.update(move |app| pick(app, row));
                }
            }
        }
    }

    /// 窗口里 `y` 那一行是第几条。
    fn row_at(&self, cx: &EventCx<'_, S>, y: f64) -> Option<usize> {
        let local = (y - f64::from(cx.bounds().y)) / f64::from(cx.scale()) - f64::from(PADDING);
        let index = (local / f64::from(ROW_HEIGHT)).floor();
        (index >= 0.0 && (index as usize) < self.rows.len()).then_some(index as usize)
    }

    /// 指针换到了第 `row` 条上（`None` 是不在哪条上）：高亮跟过去。
    fn hover(&mut self, row: Option<usize>, cx: &mut EventCx<'_, S>) {
        if self.hovered != row {
            self.hovered = row;
            self.aim_glow(cx.scale());
            cx.invalidate(Change::ANIMATE);
        }
    }

    fn aim_glow(&mut self, scale: f32) {
        let radius = self.row_radius;
        let visible = Rect::new(0, 0, self.width, self.row(self.rows.len(), scale).y);
        let mut glow = std::mem::replace(&mut self.glow, Glow::new());
        let place = |index: usize| {
            let rect = self.row(index, scale);
            Some((
                Spot {
                    rect,
                    radius,
                    ring: None,
                },
                visible,
            ))
        };
        let pointed = self.hovered.map(|index| (index, Parking::Elsewhere));
        glow.aim(pointed, None, &place, visible, scale);
        self.glow = glow;
    }
}

impl<S: 'static> Widget<S> for SuggestionList<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: SuggestionList<S> = newer(newer_widget);
        let mut change = Change::paint_if(&self.chosen, &incoming.chosen);
        if self.rows != incoming.rows || self.remove.is_some() != incoming.remove.is_some() {
            self.shaped = None;
            change |= Change::LAYOUT | Change::PAINT;
        }
        self.rows = incoming.rows;
        self.chosen = incoming.chosen;
        self.on_pick = incoming.on_pick;
        self.entries = incoming.entries;
        self.remove = incoming.remove;
        self.footer = incoming.footer;
        change
    }

    fn layer(&self) -> Option<Layer> {
        Some(Layer::Dropdown)
    }

    fn reach(&self) -> f32 {
        SHADOW_SIGMA + SHADOW_OFFSET
    }

    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<Node> {
        Some(Node::new(Role::ListBox))
    }

    fn accessible_parts(&self, cx: &AccessCx<'_, S>) -> Vec<Node> {
        let bounds = cx.bounds();
        let part = |role, label: &str, area: Rect| {
            let mut node = Node::new(role);
            node.set_label(label);
            node.add_action(accesskit::Action::Click);
            node.set_bounds(access_rect(area.translate(bounds.x, bounds.y)));
            node
        };
        let rows = self.rows.iter().enumerate().map(|(index, label)| {
            let mut node = part(Role::ListBoxOption, label, self.row(index, cx.scale()));
            node.set_selected(self.chosen == Some(index));
            node
        });
        let crosses = self.remove.iter().flat_map(|(label, _)| {
            (0..self.entries).filter_map(move |index| {
                let area = self.cross_area(index, cx.scale())?;
                Some(part(Role::Button, label, area))
            })
        });
        rows.chain(crosses).collect()
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let size = cx.font_px(cx.theme().text.body);
        if self.shaped.as_ref().is_none_or(|(at, _)| *at != size) {
            let lines = self
                .rows
                .iter()
                .map(|row| cx.text().line(row, size, FontWeight::Regular))
                .collect();
            self.shaped = Some((size, lines));
            self.cross = Some(cx.text().line("×", size, FontWeight::Regular));
            self.shown.set_target(1.0);
            cx.animate();
        }
        let height = cx.px(2.0 * PADDING + self.rows.len() as f32 * ROW_HEIGHT);
        // 和输入框一样宽（框架给的下限）。
        let own = constraints.fit(
            Frame::default(),
            Extent::new(constraints.min.width, height.round()),
            cx.scale(),
        );
        self.width = own.width.round() as i32;
        self.row_radius = cx.px(cx.theme().radius.inner);
        self.aim_glow(cx.scale());
        own
    }

    /// 键盘留在输入框里：在这里按不算按在别处，框不丢焦点。
    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        match *event {
            Event::PointerMoved { y, .. } => {
                let row = self.row_at(cx, y);
                self.hover(row, cx);
                self.glow.pointer_moved();
                Status::Handled
            }
            Event::Hovered(false) => {
                self.hover(None, cx);
                Status::Ignored
            }
            Event::PointerPressed { x, y, button } => {
                cx.keep_focus();
                if let (PointerButton::Primary, Some(row)) = (button, self.row_at(cx, y)) {
                    self.press(row, (x, y), cx);
                }
                Status::Handled
            }
            // 读屏软件按的：`entries` 往后的编号是各条的叉。
            Event::Activate(Pressed::Part(part)) => {
                match (part.checked_sub(self.rows.len()), &self.remove) {
                    (Some(row), Some((_, remove))) => {
                        let remove = Rc::clone(remove);
                        cx.update(move |app| remove(app, row));
                    }
                    _ => self.choose(part, cx),
                }
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }

    fn pointer_shape(&self) -> PointerShape {
        hand(self.on_pick.is_some() && self.hovered.is_some())
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.shown.step(seconds);
        self.glow.step(seconds);
        let shown = (self.shown.value().clamp(0.0, 1.0) * 255.0).round() as u8;
        let look = (shown, self.glow.look());
        let change = Change::paint_if(&(self.painted_shown, self.painted_glow), &look);
        (self.painted_shown, self.painted_glow) = look;
        Animation {
            change,
            running: !self.shown.is_settled() || self.glow.is_running(),
            ..Animation::IDLE
        }
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let Some((_, lines)) = &self.shaped else {
            return;
        };
        let (bounds, palette) = (cx.bounds, &cx.theme.palette);
        let alpha = f32::from(self.painted_shown) / 255.0;
        let radius = cx.px(cx.theme.radius.popover);
        let shadow = palette.shadow.with_alpha(palette.shadow.a * alpha);
        let offset = cx.px(SHADOW_OFFSET).round() as i32;
        painter.draw_shadow(bounds, offset, radius, cx.px(SHADOW_SIGMA), shadow);
        painter.fill_rounded_rect(bounds, radius, palette.popover.with_alpha(alpha));
        if let Some(chosen) = self.chosen {
            let row = self.row(chosen, cx.scale).translate(bounds.x, bounds.y);
            let color = palette.accent_soft.with_alpha(alpha);
            painter.fill_rounded_rect(row, self.row_radius, color);
        }
        if let Some(look) = self.painted_glow {
            let (left, top) = (bounds.x as f32, bounds.y as f32);
            look.placed(|x| left + x, |y| top + y)
                .paint(painter, bounds, cx.theme, alpha);
        }
        let inset = cx.px(TEXT_INSET).round() as i32;
        for (index, line) in lines.iter().enumerate() {
            let row = self.row(index, cx.scale).translate(bounds.x, bounds.y);
            let color = match self.chosen == Some(index) {
                true => palette.on_accent_soft,
                false => palette.text,
            };
            let y = row.y + ((row.height as f32 - line.height()) / 2.0).round() as i32;
            let cross = self.cross_area(index, cx.scale);
            line.draw_middle_fitted(
                painter,
                cx.text,
                row.x + inset,
                y,
                row.width - 2 * inset - cross.map_or(0, |area| area.width),
                color.with_alpha(alpha),
            );
            if let (Some(area), Some(sign)) = (cross, &self.cross) {
                let area = area.translate(bounds.x, bounds.y);
                let x = area.x + ((area.width as f32 - sign.width()) / 2.0).round() as i32;
                sign.draw(painter, cx.text, x, y, palette.muted.with_alpha(alpha));
            }
        }
    }
}

crate::into_element!(generic SuggestionList);
