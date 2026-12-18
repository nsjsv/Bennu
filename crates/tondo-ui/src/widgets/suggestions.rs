//! 输入框下面贴着的一列建议（地址栏的路径补全）：和输入框一样宽，盖在下面的东西上（在窗口里，不另开一块面），
//! 键盘一直在输入框里。应用说哪条是选着的（上下键挑的，垫着强调色的淡底）；指针下的那条垫着和菜单一样的
//! 高亮，点一条交给应用。

use std::rc::Rc;

use tondo::accesskit::{self, Node, Role};
use tondo::{FontWeight, Painter, PointerButton, Rect, Spring, SpringParams, TextLine};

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

pub struct Suggestions<S: 'static> {
    /// 新描述带来的输入框，交给树以后就空了。
    field: Option<Element<S>>,
    /// 输入框要多大：父控件排版时问的是这个节点。
    field_frame: Frame,
    rows: Rc<[String]>,
    chosen: Option<usize>,
    on_pick: Option<PickAction<S>>,
}

/// 给输入框 `field` 下面挂一列建议 `rows`；没有建议时什么都不挂。
pub fn suggestions<S: 'static>(
    field: impl Into<Element<S>>,
    rows: impl IntoIterator<Item = impl Into<String>>,
) -> Suggestions<S> {
    Suggestions {
        field: Some(field.into()),
        field_frame: Frame::default(),
        rows: rows.into_iter().map(Into::into).collect(),
        chosen: None,
        on_pick: None,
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

    fn list(&self) -> Option<Element<S>> {
        (!self.rows.is_empty()).then(|| {
            Element::new(SuggestionList {
                rows: Rc::clone(&self.rows),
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
        // 建议挂在排版时：换了就重排。
        let change = Change::layout_if(
            &(&self.rows, self.chosen),
            &(&incoming.rows, incoming.chosen),
        );
        self.field = incoming.field;
        self.rows = incoming.rows;
        self.chosen = incoming.chosen;
        self.on_pick = incoming.on_pick;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let field = self.field.take().expect("每份新描述都带着输入框");
        self.field_frame = field.widget.frame();
        Children::New(std::iter::once(field).chain(self.list()).collect())
    }

    fn frame(&self) -> Frame {
        self.field_frame
    }

    fn paints(&self) -> bool {
        false
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let field = cx.children()[0];
        let size = cx.measure(field, constraints);
        cx.place(field, 0.0, 0.0);
        cx.set_float(self.list());
        size
    }
}

crate::into_element!(generic Suggestions);

/// 那一列本身：圆角的浮起一块，一行一条，自己画（几条建议不值得每条一个控件）。
pub(crate) struct SuggestionList<S> {
    rows: Rc<[String]>,
    chosen: Option<usize>,
    on_pick: Option<PickAction<S>>,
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
        if self.rows != incoming.rows {
            self.shaped = None;
            change |= Change::LAYOUT | Change::PAINT;
        }
        self.rows = incoming.rows;
        self.chosen = incoming.chosen;
        self.on_pick = incoming.on_pick;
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
        self.rows
            .iter()
            .enumerate()
            .map(|(index, label)| {
                let mut node = Node::new(Role::ListBoxOption);
                node.set_label(label.as_str());
                node.set_selected(self.chosen == Some(index));
                node.add_action(accesskit::Action::Click);
                let row = self.row(index, cx.scale()).translate(bounds.x, bounds.y);
                node.set_bounds(access_rect(row));
                node
            })
            .collect()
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
            self.shown.set_target(1.0);
            cx.animate();
        }
        let height = cx.px(2.0 * PADDING + self.rows.len() as f32 * ROW_HEIGHT);
        let own = constraints.fit(
            Frame::default(),
            Extent::new(constraints.max.width, height.round()),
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
            Event::PointerPressed { y, button, .. } => {
                cx.keep_focus();
                if let (PointerButton::Primary, Some(row), Some(pick)) =
                    (button, self.row_at(cx, y), self.on_pick.clone())
                {
                    cx.update(move |app| pick(app, row));
                }
                Status::Handled
            }
            Event::Activate(Pressed::Part(row)) => {
                if let Some(pick) = self.on_pick.clone() {
                    cx.update(move |app| pick(app, row));
                }
                Status::Handled
            }
            _ => Status::Ignored,
        }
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
            line.draw_fitted(
                painter,
                cx.text,
                row.x + inset,
                y,
                row.width - 2 * inset,
                color.with_alpha(alpha),
            );
        }
    }
}

crate::into_element!(generic SuggestionList);
