//! 停靠栏里的一格：头上一排面板的名字（按下交给栏：点了换过去、拖着换地方），下面是显示着的那个面板。

use tondo::{accesskit, FontWeight, Painter, PointerShape, Rect, TextLine};

use super::press::{hand, Pressable};
use super::tag::MARK_WIDTH;
use crate::glow::Spot;
use crate::theme::Theme;
use crate::units::{Constraints, Extent};
use crate::widget::{
    newer, AccessCx, Animation, Change, Event, EventCx, LayoutCx, PaintCx, Status, Widget,
};

/// 尺寸（逻辑像素）。
pub(super) const HEADER: f32 = 32.0;
/// 标签条两头、标签之间、标签上下留多少。
const STRIP_INSET: f32 = 4.0;
const TAB_GAP: f32 = 4.0;
const TAB_INSET_Y: f32 = 3.0;
/// 只有一个面板时名字离左边多远。
const TITLE_INSET: f32 = 12.0;
/// × 离头的右边多远。
const MARK_INSET: f32 = 2.0;

/// 一格的内容（第一个子控件）和它头上各面板的头（后面几个，没有头时一个都没有）。
pub(super) struct DockCell;

impl<S: 'static> Widget<S> for DockCell {
    /// 只摆子控件，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, _: Box<dyn Widget<S>>) -> Change {
        Change::NONE
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let Extent { width, height } = constraints.max;
        let children = cx.children();
        let (content, heads) = children.split_first().expect("一格总有内容");
        let header = match heads {
            [] => 0.0,
            _ => cx.px(HEADER).round(),
        };
        cx.measure(*content, Constraints::tight(width, height - header));
        cx.place(*content, 0.0, header);
        let rects = head_rects(heads.len(), width, header, cx.scale());
        for (head, rect) in heads.iter().zip(rects) {
            let size = Constraints::tight(rect.width as f32, rect.height as f32);
            cx.measure(*head, size);
            cx.place(*head, rect.x as f32, rect.y as f32);
        }
        constraints.max
    }
}

/// 一格头上各面板的头在哪（物理像素，离这一格的左上角多远）：没有头是空的，只有一个是整条，几个是一排等宽的标签，两头、中间、上下
/// 留一点。
pub(super) fn head_rects(count: usize, width: f32, header: f32, scale: f32) -> Vec<Rect> {
    if count <= 1 {
        return vec![Rect::new(0, 0, width as i32, header as i32); count];
    }
    let px = |logical: f32| (logical * scale).round();
    let (inset, gap, inset_y) = (px(STRIP_INSET), px(TAB_GAP), px(TAB_INSET_Y));
    let each = (width - 2.0 * inset - gap * (count - 1) as f32) / count as f32;
    let height = header - 2.0 * inset_y;
    (0..count)
        .map(|index| {
            let left = (inset + (each + gap) * index as f32).round();
            let right = (inset + (each + gap) * index as f32 + each).round();
            Rect::new(
                left as i32,
                inset_y as i32,
                (right - left) as i32,
                height as i32,
            )
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Look {
    /// 一格只有这一个面板：头是一整条，名字靠左。
    Title,
    /// 叠着的几个之一：显示着的那个是凸起的一块。
    Tab { active: bool },
}

/// 一个面板的头：名字、能关时后面的 ×（子控件）。按下交给栏（点了换过去、拖着换地方）。
pub(super) struct DockTab {
    label: String,
    look: Look,
    /// 后面有 ×：名字让出那一头。
    closable: bool,
    /// 排好的名字和排的字号（物理像素）。
    shaped: Option<(f32, TextLine)>,
    /// 没显示的标签悬停时的淡底（浮层里自己画）。
    pressable: Pressable,
}

impl DockTab {
    pub(super) fn new(label: String, look: Look, closable: bool) -> Self {
        Self {
            label,
            look,
            closable,
            shaped: None,
            pressable: Pressable::new(),
        }
    }

    /// 名字的字重：只有一个面板时是小标题的样子。
    fn weight(&self) -> FontWeight {
        match self.look {
            Look::Title => FontWeight::Semibold,
            Look::Tab { .. } => FontWeight::Medium,
        }
    }
}

impl<S: 'static> Widget<S> for DockTab {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: DockTab = newer(newer_widget);
        let mut change = Change::paint_if(&self.look, &incoming.look);
        if self.look != incoming.look {
            change |= Change::ACCESS;
        }
        if self.label != incoming.label || self.weight() != incoming.weight() {
            self.shaped = None;
            change |= Change::LAYOUT | Change::PAINT | Change::ACCESS;
        }
        change |= Change::paint_if(&self.closable, &incoming.closable);
        self.label = incoming.label;
        self.look = incoming.look;
        self.closable = incoming.closable;
        change
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let size = cx.font_px(cx.theme().text.caption);
        if self.shaped.as_ref().is_none_or(|(at, _)| *at != size) {
            let line = cx.text().line(&self.label, size, self.weight());
            self.shaped = Some((size, line));
        }
        let own = constraints.max;
        if let Some(&close) = cx.children().first() {
            let width = cx.px(MARK_WIDTH).round();
            cx.measure(close, Constraints::tight(width, own.height));
            cx.place(close, own.width - width - cx.px(MARK_INSET).round(), 0.0);
        }
        own
    }

    fn hover_spot(&self, bounds: Rect, scale: f32, theme: &Theme) -> Option<Spot> {
        match self.look {
            Look::Tab { active: false } => Some(Spot::filling(bounds, theme.radius.control, scale)),
            Look::Tab { active: true } | Look::Title => None,
        }
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let (bounds, palette) = (cx.bounds, &cx.theme.palette);
        let radius = cx.px(cx.theme.radius.control);
        let hover = self.pressable.hover_amount();
        let color = match self.look {
            Look::Tab { active: true } => {
                painter.fill_rounded_rect(bounds, radius, palette.high);
                palette.text
            }
            Look::Tab { active: false } => {
                if hover > 0.0 && !cx.glow_covers_hover() {
                    painter.fill_rounded_rect(bounds, radius, palette.state_layer(0.07 * hover));
                }
                palette.muted.mix(palette.text, hover)
            }
            Look::Title => palette.muted,
        };
        let Some((_, line)) = &self.shaped else {
            return;
        };
        // × 占着右边那一头，名字在剩下的地方里。
        let reserved = match self.closable {
            true => cx.px(MARK_WIDTH + MARK_INSET).round() as i32,
            false => 0,
        };
        let room = bounds.width - reserved;
        let y = bounds.y + ((bounds.height as f32 - line.height()) / 2.0).round() as i32;
        match self.look {
            Look::Title => {
                let x = bounds.x + cx.px(TITLE_INSET).round() as i32;
                line.draw_fitted(painter, cx.text, x, y, room - (x - bounds.x), color);
            }
            Look::Tab { .. } => {
                let fitted = (line.width().ceil() as i32).min(room);
                let x = bounds.x + (room - fitted) / 2;
                line.draw_fitted(painter, cx.text, x, y, fitted, color);
            }
        }
    }

    fn event(&mut self, event: &Event, _cx: &mut EventCx<'_, S>) -> Status {
        if let Event::Hovered(inside) = event {
            self.pressable.hover(*inside);
        }
        Status::Ignored
    }

    /// 只有一个面板时它是小标题，点了没有别的可换。
    fn pointer_shape(&self) -> PointerShape {
        hand(matches!(self.look, Look::Tab { .. }))
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.pressable.animate(seconds)
    }

    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<accesskit::Node> {
        let mut node = accesskit::Node::new(accesskit::Role::Tab);
        node.set_label(self.label.as_str());
        if let Look::Tab { active } = self.look {
            node.set_selected(active);
        }
        Some(node)
    }
}
