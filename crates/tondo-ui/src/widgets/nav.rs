//! 导航列表（侧栏）：分组的小标题和带图标的项，选中块在项之间滑过去，悬停的淡底跟着指针在项
//! 之间滑。小标题、每一项、选中块、悬停块都是子控件：动的时候只重画动了的那几块。

use std::rc::Rc;

use tondo::accesskit::{Action, Node, Role};
use tondo::{FontWeight, Painter, PointerButton, Rect, Spring, SpringParams, TextLine};

use super::icon::{draw_icon, Icon};
use super::jelly::JellySpan;
use super::text::text;
use crate::element::Element;
use crate::theme::Tone;
use crate::units::{Constraints, Extent, Frame, Length};
use crate::widget::{
    newer, AccessCx, Animation, Change, Children, Event, EventCx, LayoutCx, PaintCx, Pressed,
    Status, Widget,
};

/// 尺寸（逻辑像素）。
const TOP: f32 = 4.0;
const CAPTION_HEIGHT: f32 = 30.0;
const ROW_HEIGHT: f32 = 40.0;
const ROW_GAP: f32 = 2.0;
const GROUP_GAP: f32 = 10.0;
/// 没有小标题的组上面多空这么多：组和组只靠留白分开（设置窗口的分类栏），比有小标题时空得少。
const QUIET_GAP: f32 = 12.0;
const INSET: f32 = 16.0;
const ICON: f32 = 20.0;
const ICON_GAP: f32 = 12.0;

struct Section<T> {
    caption: String,
    entries: Vec<(String, Icon, T)>,
}

type SelectAction<S, T> = Rc<dyn Fn(&mut S, T)>;
type ChooseAction<S> = Rc<dyn Fn(&mut S)>;

pub struct Nav<S: 'static, T: 'static> {
    sections: Vec<Section<T>>,
    selected: T,
    action: Option<SelectAction<S, T>>,
    frame: Frame,
    /// 选中块的上下边（按行高算，离导航顶几行）：走的时候拉长，到了晃一下。
    pill: JellySpan,
    /// 上次排版放选中块的上下边（物理像素）。
    placed_pill: (i32, i32),
    /// 选中块已经放到过位置：头一次直接放，不从顶上滑下来。
    pill_placed: bool,
    /// 上次排版时的缩放：动画按它换算选中块走到哪个像素。
    scale: f32,
    /// 悬停的淡底：上下边（按行高算）、浓淡，指针在第几项上；上次排版摆的样子。
    hover: JellySpan,
    hover_shown: Spring,
    hovered: Option<usize>,
    placed_hover: (i32, i32, u8),
}

/// 侧栏：`nav(self.place).section("位置", [("主目录", Icon::Home, Place::Home)])`。
pub fn nav<S: 'static, T: PartialEq + Clone + 'static>(selected: T) -> Nav<S, T> {
    Nav {
        sections: Vec::new(),
        selected,
        action: None,
        frame: Frame {
            width: Length::Fixed(212.0),
            height: Length::Hug,
        },
        pill: JellySpan::new(0.0, 1.0),
        placed_pill: (0, 0),
        pill_placed: false,
        scale: 1.0,
        hover: JellySpan::new(0.0, 1.0),
        hover_shown: Spring::new(0.0, SpringParams::FADE),
        hovered: None,
        placed_hover: (0, 0, 0),
    }
}

impl<S: 'static, T: PartialEq + Clone + 'static> Nav<S, T> {
    /// 一组项，`caption` 是上面的小标题；空的不画小标题，只和上一组隔开一点。
    pub fn section<L: Into<String>>(
        mut self,
        caption: impl Into<String>,
        entries: impl IntoIterator<Item = (L, Icon, T)>,
    ) -> Self {
        let entries = entries
            .into_iter()
            .map(|(label, icon, value)| (label.into(), icon, value))
            .collect();
        self.sections.push(Section {
            caption: caption.into(),
            entries,
        });
        self
    }

    pub fn on_select(mut self, action: impl Fn(&mut S, T) + 'static) -> Self {
        self.action = Some(Rc::new(action));
        self
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.frame.width = width.into();
        self
    }

    fn entries(&self) -> impl Iterator<Item = &(String, Icon, T)> {
        self.sections.iter().flat_map(|section| &section.entries)
    }

    /// 每个小标题和每项的顶边（逻辑像素），以及总高。
    fn tops(&self) -> (Vec<f32>, Vec<f32>, f32) {
        let (mut captions, mut rows) = (Vec::new(), Vec::new());
        let mut y = TOP;
        for (index, section) in self.sections.iter().enumerate() {
            captions.push(y);
            y += match (section.caption.is_empty(), index) {
                (false, _) => CAPTION_HEIGHT,
                (true, 0) => 0.0,
                (true, _) => QUIET_GAP,
            };
            for _ in &section.entries {
                rows.push(y);
                y += ROW_HEIGHT + ROW_GAP;
            }
            y += GROUP_GAP;
        }
        (captions, rows, y)
    }

    /// 选中块现在的上下边（物理像素），按上次排版的缩放。
    fn pill_pixels(&self) -> (i32, i32) {
        let row = f64::from(ROW_HEIGHT * self.scale);
        let (top, bottom) = self.pill.edges();
        ((top * row).round() as i32, (bottom * row).round() as i32)
    }

    /// 悬停块现在的上下边（物理像素）和浓淡。
    fn hover_look(&self) -> (i32, i32, u8) {
        let row = f64::from(ROW_HEIGHT * self.scale);
        let (top, bottom) = self.hover.edges();
        let shown = (self.hover_shown.value().clamp(0.0, 1.0) * 255.0).round() as u8;
        (
            (top * row).round() as i32,
            (bottom * row).round() as i32,
            shown,
        )
    }

    /// 指针在第 `index` 项上（`None` 是不在项上）：悬停块滑过去；从外面进来的就在那里淡入。
    fn hover_over(&mut self, index: Option<usize>) {
        if index == self.hovered {
            return;
        }
        self.hovered = index;
        let Some(top) = index.map(|index| self.tops().1[index]) else {
            self.hover_shown.set_target(0.0);
            return;
        };
        let top = f64::from(top / ROW_HEIGHT);
        if self.hover_shown.value() < 0.05 {
            self.hover.jump_to(top, top + 1.0);
        } else {
            self.hover.move_to(top, top + 1.0);
        }
        self.hover_shown.set_target(1.0);
    }

    fn selected_top(&self) -> Option<f32> {
        let index = self
            .entries()
            .position(|(_, _, value)| *value == self.selected)?;
        Some(self.tops().1[index])
    }
}

impl<S: 'static, T: PartialEq + Clone + 'static> Widget<S> for Nav<S, T> {
    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<Node> {
        Some(Node::new(Role::ListBox))
    }
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Nav<S, T> = newer(newer_widget);
        let mut change = Change::layout_if(&self.frame, &incoming.frame);
        let moved = self.selected != incoming.selected;
        self.sections = incoming.sections;
        self.selected = incoming.selected;
        self.action = incoming.action;
        self.frame = incoming.frame;
        if let (true, Some(top)) = (moved, self.selected_top()) {
            let top = f64::from(top / ROW_HEIGHT);
            self.pill.move_to(top, top + 1.0);
            change |= Change::ANIMATE;
        }
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let mut children = vec![
            Element::new(NavPill),
            Element::new(NavHover {
                shown: self.placed_hover.2,
            }),
        ];
        children.extend(self.sections.iter().map(|section| {
            Element::from(
                text(section.caption.as_str())
                    .size(12.0)
                    .weight(FontWeight::Medium)
                    .tone(Tone::Muted),
            )
        }));
        children.extend(self.entries().map(|(label, icon, value)| {
            Element::new(NavItem {
                label: label.clone(),
                icon: icon.clone(),
                selected: *value == self.selected,
                choose: self.action.clone().map(|action| {
                    let value = value.clone();
                    Rc::new(move |app: &mut S| action(app, value.clone())) as ChooseAction<S>
                }),
                shaped: None,
            })
        }));
        Children::New(children)
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let scale = cx.scale();
        self.scale = scale;
        let (caption_tops, row_tops, height) = self.tops();
        let own = constraints.fit(self.frame, Extent::new(cx.px(212.0), height * scale), scale);
        let children = cx.children();
        let (pill, hover, rest) = (children[0], children[1], &children[2..]);
        let (captions, items) = rest.split_at(self.sections.len());
        for (caption, top) in captions.iter().zip(&caption_tops) {
            let size = cx.measure(*caption, Constraints::new(own.width, cx.px(CAPTION_HEIGHT)));
            let y = top * scale + (cx.px(CAPTION_HEIGHT) - size.height) / 2.0;
            cx.place(*caption, cx.px(INSET), y.round());
        }
        let row = Constraints::tight(own.width, cx.px(ROW_HEIGHT).round());
        for (item, top) in items.iter().zip(&row_tops) {
            cx.measure(*item, row);
            cx.place(*item, 0.0, (top * scale).round());
        }
        if !self.pill_placed {
            if let Some(top) = self.selected_top() {
                let top = f64::from(top / ROW_HEIGHT);
                self.pill.jump_to(top, top + 1.0);
                self.pill_placed = true;
            }
        }
        self.placed_pill = self.pill_pixels();
        let (top, bottom) = self.placed_pill;
        let pill_size = if self.selected_top().is_some() {
            Constraints::tight(own.width, (bottom - top) as f32)
        } else {
            Constraints::tight(0.0, 0.0)
        };
        cx.measure(pill, pill_size);
        cx.place(pill, 0.0, top as f32);
        self.placed_hover = self.hover_look();
        let (top, bottom, shown) = self.placed_hover;
        let hover = cx.update_child(hover, Element::new(NavHover { shown }));
        cx.measure(hover, Constraints::tight(own.width, (bottom - top) as f32));
        cx.place(hover, 0.0, top as f32);
        own
    }

    /// 悬停块跟着指针：落在哪一项上（小标题、项之间的空隙不算）。
    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        match *event {
            Event::PointerMoved { y, .. } => {
                let local = ((y - f64::from(cx.bounds().y)) / f64::from(cx.scale())) as f32;
                let index = self
                    .tops()
                    .1
                    .iter()
                    .position(|top| (*top..top + ROW_HEIGHT).contains(&local));
                self.hover_over(index);
            }
            Event::Hovered(false) => self.hover_over(None),
            _ => {}
        }
        Status::Ignored
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.pill.step(seconds);
        self.hover.step(seconds);
        self.hover_shown.step(seconds);
        // 选中块、悬停块在排版时摆：走到了新的像素（浓淡）才要重排。
        let moved =
            (self.pill_pixels(), self.hover_look()) != (self.placed_pill, self.placed_hover);
        Animation {
            change: if moved { Change::LAYOUT } else { Change::NONE },
            running: !self.pill.is_settled()
                || !self.hover.is_settled()
                || !self.hover_shown.is_settled(),
            ..Animation::IDLE
        }
    }
}

impl<S: 'static, T: PartialEq + Clone + 'static> From<Nav<S, T>> for Element<S> {
    fn from(nav: Nav<S, T>) -> Self {
        Element::new(nav)
    }
}

/// 垫在选中项底下的淡底。位置由导航定。
struct NavPill;

impl<S: 'static> Widget<S> for NavPill {
    fn merge(&mut self, _newer: Box<dyn Widget<S>>) -> Change {
        Change::NONE
    }

    fn layout(&mut self, _cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        constraints.min
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        painter.fill_rounded_rect(
            cx.bounds,
            cx.px(cx.theme.radius.control),
            cx.theme.palette.accent_soft,
        );
    }
}

/// 悬停的淡底：跟着指针在项之间滑，位置、浓淡由导航定。
pub(crate) struct NavHover {
    shown: u8,
}

impl<S: 'static> Widget<S> for NavHover {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: NavHover = newer(newer_widget);
        let change = Change::paint_if(&self.shown, &incoming.shown);
        self.shown = incoming.shown;
        change
    }

    fn layout(&mut self, _cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        constraints.min
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        if self.shown == 0 {
            return;
        }
        let layer = cx
            .theme
            .palette
            .state_layer(0.07 * f32::from(self.shown) / 255.0);
        painter.fill_rounded_rect(cx.bounds, cx.px(cx.theme.radius.control), layer);
    }
}

/// 导航里的一项：图标加名字，选中时换强调色（底色是导航垫在底下的选中块、悬停块）。
struct NavItem<S: 'static> {
    label: String,
    icon: Icon,
    selected: bool,
    choose: Option<ChooseAction<S>>,
    shaped: Option<(f32, TextLine)>,
}

impl<S: 'static> Widget<S> for NavItem<S> {
    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<Node> {
        let mut node = Node::new(Role::ListBoxOption);
        node.set_label(self.label.as_str());
        node.set_selected(self.selected);
        if self.choose.is_some() {
            node.add_action(Action::Click);
        }
        Some(node)
    }
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: NavItem<S> = newer(newer_widget);
        let mut change = Change::paint_if(
            &(&self.icon, self.selected),
            &(&incoming.icon, incoming.selected),
        );
        if self.label != incoming.label {
            self.shaped = None;
            change |= Change::LAYOUT | Change::PAINT;
        }
        self.label = incoming.label;
        self.icon = incoming.icon;
        self.selected = incoming.selected;
        self.choose = incoming.choose;
        change
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let size = cx.font_px(13.0);
        if self.shaped.as_ref().is_none_or(|(at, _)| *at != size) {
            self.shaped = Some((size, cx.text().line(&self.label, size, FontWeight::Medium)));
        }
        constraints.min
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let (bounds, palette) = (cx.bounds, &cx.theme.palette);
        let icon = cx.px(ICON).round() as i32;
        let frame = Rect::new(
            bounds.x + cx.px(INSET).round() as i32,
            bounds.y + (bounds.height - icon) / 2,
            icon,
            icon,
        );
        draw_icon(
            painter,
            &self.icon,
            frame,
            if self.selected {
                palette.accent
            } else {
                palette.muted
            },
        );
        if let Some((_, line)) = &self.shaped {
            let y = bounds.y + ((bounds.height as f32 - line.height()) / 2.0).round() as i32;
            let x = frame.right() + cx.px(ICON_GAP).round() as i32;
            line.draw(
                painter,
                cx.text,
                x,
                y,
                if self.selected {
                    palette.on_accent_soft
                } else {
                    palette.text
                },
            );
        }
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        match *event {
            Event::PointerPressed {
                button: PointerButton::Primary,
                ..
            }
            | Event::Activate(Pressed::Itself) => {
                if let (Some(choose), false) = (self.choose.clone(), self.selected) {
                    cx.update(|app| choose(app));
                }
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }
}
