//! 停靠栏里的一格：头上一排面板的名字（按下交给栏：点了换过去、拖着换地方），下面是显示着的那个面板。

use tondo::{accesskit, FontWeight, Painter, PointerShape, Rect, Spring, SpringParams, TextLine};

use super::chosen_block::ChosenBlock;
use super::press::{hand, Pressable};
use super::tag::MARK_WIDTH;
use crate::glow::Spot;
use crate::theme::Theme;
use crate::tree::NodeId;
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

/// 一格：头一个子控件是内容；有头的接着是显示着的那个标签底下垫的一块，再后面是各面板的头。
pub(super) struct DockCell {
    /// 显示着的是第几个面板。
    active: usize,
    block: ChosenBlock,
    /// 各个头现在画在哪（左右两头，物理像素）。
    drawn: Vec<(NodeId, f32, f32)>,
    /// 叠进来、拿走一个面板时各个头那时在哪，和从那里到新的地方走了几成。
    from: Vec<(NodeId, f32, f32)>,
    moved: Spring,
}

impl DockCell {
    pub(super) fn new(active: usize) -> Self {
        Self {
            active,
            block: ChosenBlock::new(),
            drawn: Vec::new(),
            from: Vec::new(),
            moved: Spring::new(1.0, SpringParams::REARRANGE),
        }
    }

    /// 各个头这一帧的左右两头：从原来的地方走到 `rects`，新来的从右边撑开。
    fn heads_drawn(&mut self, heads: &[NodeId], rects: &[Rect], width: f32) {
        let same = self.drawn.iter().map(|(head, ..)| head).eq(heads);
        if !same && !self.drawn.is_empty() {
            self.from = std::mem::take(&mut self.drawn);
            self.moved.jump_to(0.0);
            self.moved.set_target(1.0);
        }
        let moved = self.moved.value() as f32;
        let towards = |from: f32, to: i32| (from + (to as f32 - from) * moved).round();
        let place = |(head, rect): (&NodeId, &Rect)| {
            let before = self.from.iter().find(|(before, ..)| before == head);
            let (left, right) = before.map_or((width, width), |(_, left, right)| (*left, *right));
            (*head, towards(left, rect.x), towards(right, rect.right()))
        };
        self.drawn = heads.iter().zip(rects).map(place).collect();
    }
}

impl<S: 'static> Widget<S> for DockCell {
    /// 只摆子控件，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: DockCell = newer(newer_widget);
        let change = Change::layout_if(&self.active, &incoming.active);
        self.active = incoming.active;
        change
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let Extent { width, height } = constraints.max;
        let children = cx.children();
        let (content, headed) = children.split_first().expect("一格总有内容");
        let header = match headed {
            [] => 0.0,
            _ => cx.px(HEADER).round(),
        };
        cx.measure(*content, Constraints::tight(width, height - header));
        cx.place(*content, 0.0, header);
        let Some((block, heads)) = headed.split_first() else {
            self.drawn.clear();
            return constraints.max;
        };
        let rects = head_rects(heads.len(), width, header, cx.scale());
        self.heads_drawn(heads, &rects, width);
        for (&(head, left, right), rect) in self.drawn.iter().zip(&rects) {
            cx.measure(head, Constraints::tight(right - left, rect.height as f32));
            cx.place(head, left, rect.y as f32);
        }
        // 只有一个面板时头是一整条小标题，底下不垫。
        let (left, right) = match heads.len() {
            1 => {
                self.block.vanish();
                (0.0, 0.0)
            }
            _ => {
                let (chosen, left, right) = self.drawn[self.active];
                self.block.follow(chosen, left, right)
            }
        };
        let tab = rects[self.active];
        cx.measure(*block, Constraints::tight(right - left, tab.height as f32));
        cx.place(*block, left, tab.y as f32);
        if !self.moved.is_settled() || !self.block.is_settled() {
            cx.animate();
        }
        constraints.max
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let moving = !self.moved.is_settled();
        self.moved.step(seconds);
        let change = match self.block.step(seconds) || moving {
            true => Change::LAYOUT,
            false => Change::NONE,
        };
        Animation {
            change,
            running: !self.moved.is_settled() || !self.block.is_settled(),
            ..Animation::IDLE
        }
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
    /// 叠着的几个之一：显示着的那个底下垫着一块（[`ChosenBlock`]）。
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
    /// 0 → 1：名字从靠左（小标题）挪到中间（标签）走了几成。
    centered: Spring,
}

impl DockTab {
    pub(super) fn new(label: String, look: Look, closable: bool) -> Self {
        Self {
            label,
            look,
            closable,
            shaped: None,
            pressable: Pressable::new(),
            centered: Spring::new(Self::centering(look), SpringParams::REARRANGE),
        }
    }

    fn centering(look: Look) -> f64 {
        match look {
            Look::Title => 0.0,
            Look::Tab { .. } => 1.0,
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
        let centering = Self::centering(incoming.look);
        if self.centered.target() != centering {
            self.centered.set_target(centering);
            change |= Change::ANIMATE;
        }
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
            Look::Tab { active: true } => palette.text,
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
        let fitted = (line.width().ceil() as i32).min(room);
        let (left, middle) = (cx.px(TITLE_INSET), (room - fitted) as f32 / 2.0);
        let inset = (left + (middle - left) * self.centered.value() as f32).round() as i32;
        // 刚开始撑开的头还放不下名字。
        if room > inset {
            line.draw_fitted(painter, cx.text, bounds.x + inset, y, room - inset, color);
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
        let pressing = self.pressable.animate(seconds);
        let moving = !self.centered.is_settled();
        self.centered.step(seconds);
        let moved = match moving {
            true => Change::PAINT,
            false => Change::NONE,
        };
        Animation {
            change: pressing.change | moved,
            running: pressing.running || !self.centered.is_settled(),
            ..pressing
        }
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
