//! 导航列表（侧栏）：分组的小标题和带图标的项，选中块在项之间滑过去。小标题、每一项、选中块
//! 都是子控件：悬停一项只重画那一项。

use std::rc::Rc;

use tondo::{FontWeight, Painter, PointerButton, Rect, Spring, SpringParams, TextLine};

use super::icon::{draw_icon, Icon};
use super::text::text;
use crate::element::Element;
use crate::theme::Tone;
use crate::units::{Constraints, Extent, Frame, Length};
use crate::widget::{
    newer, Animation, Change, Children, Event, EventCx, LayoutCx, PaintCx, Status, Widget,
};

/// 尺寸（逻辑像素）。
const TOP: f32 = 4.0;
const CAPTION_HEIGHT: f32 = 30.0;
const ROW_HEIGHT: f32 = 40.0;
const ROW_GAP: f32 = 2.0;
const GROUP_GAP: f32 = 10.0;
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
    /// 选中块的顶边（逻辑像素，离导航顶多远）。
    pill: Spring,
    /// 上次排版放选中块的位置（物理像素）。
    placed_pill: i32,
    /// 选中块已经放到过位置：头一次直接放，不从顶上滑下来。
    pill_placed: bool,
    /// 上次排版时的缩放：动画按它换算选中块走到哪个像素。
    scale: f32,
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
        pill: Spring::new(0.0, SpringParams::MOTION),
        placed_pill: 0,
        pill_placed: false,
        scale: 1.0,
    }
}

impl<S: 'static, T: PartialEq + Clone + 'static> Nav<S, T> {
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
        for section in &self.sections {
            captions.push(y);
            y += CAPTION_HEIGHT;
            for _ in &section.entries {
                rows.push(y);
                y += ROW_HEIGHT + ROW_GAP;
            }
            y += GROUP_GAP;
        }
        (captions, rows, y)
    }

    fn selected_top(&self) -> Option<f32> {
        let index = self
            .entries()
            .position(|(_, _, value)| *value == self.selected)?;
        Some(self.tops().1[index])
    }
}

impl<S: 'static, T: PartialEq + Clone + 'static> Widget<S> for Nav<S, T> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Nav<S, T> = newer(newer_widget);
        let mut change = Change::layout_if(&self.frame, &incoming.frame);
        let moved = self.selected != incoming.selected;
        self.sections = incoming.sections;
        self.selected = incoming.selected;
        self.action = incoming.action;
        self.frame = incoming.frame;
        if let (true, Some(top)) = (moved, self.selected_top()) {
            self.pill.set_target(f64::from(top));
            change |= Change::ANIMATE;
        }
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let mut children = vec![Element::new(NavPill)];
        children.extend(self.sections.iter().map(|section| {
            Element::from(
                text(section.caption.as_str())
                    .size(12.0)
                    .weight(FontWeight::Semibold)
                    .tone(Tone::Muted),
            )
        }));
        children.extend(self.entries().map(|(label, icon, value)| {
            Element::new(NavItem {
                label: label.clone(),
                icon: *icon,
                selected: *value == self.selected,
                choose: self.action.clone().map(|action| {
                    let value = value.clone();
                    Rc::new(move |app: &mut S| action(app, value.clone())) as ChooseAction<S>
                }),
                shaped: None,
                hover: Spring::new(0.0, SpringParams::FADE),
                painted_hover: 0,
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
        let (pill, rest) = children.split_first().expect("第一个子控件是选中块");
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
                self.pill.jump_to(f64::from(top));
                self.pill_placed = true;
            }
        }
        self.placed_pill = (self.pill.value() * f64::from(scale)).round() as i32;
        let pill_size = if self.selected_top().is_some() {
            row
        } else {
            Constraints::tight(0.0, 0.0)
        };
        cx.measure(*pill, pill_size);
        cx.place(*pill, 0.0, self.placed_pill as f32);
        own
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.pill.step(seconds);
        // 选中块在排版时摆：走到了新的像素才要重排。
        let pill = (self.pill.value() * f64::from(self.scale)).round() as i32;
        Animation {
            change: Change::layout_if(&self.placed_pill, &pill),
            running: !self.pill.is_settled(),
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

/// 导航里的一项：图标加名字，悬停浮出淡底，选中时换强调色。
struct NavItem<S: 'static> {
    label: String,
    icon: Icon,
    selected: bool,
    choose: Option<ChooseAction<S>>,
    shaped: Option<(f32, TextLine)>,
    hover: Spring,
    painted_hover: u8,
}

impl<S: 'static> Widget<S> for NavItem<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: NavItem<S> = newer(newer_widget);
        let mut change = Change::paint_if(
            &(self.icon, self.selected),
            &(incoming.icon, incoming.selected),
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
        let size = 13.0 * cx.scale();
        if self.shaped.as_ref().is_none_or(|(at, _)| *at != size) {
            self.shaped = Some((size, cx.text().line(&self.label, size, FontWeight::Medium)));
        }
        constraints.min
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let (bounds, palette) = (cx.bounds, &cx.theme.palette);
        if self.painted_hover > 0 {
            let layer = palette.state_layer(0.07 * f32::from(self.painted_hover) / 255.0);
            painter.fill_rounded_rect(bounds, cx.px(cx.theme.radius.control), layer);
        }
        let icon = cx.px(ICON).round() as i32;
        let frame = Rect::new(
            bounds.x + cx.px(INSET).round() as i32,
            bounds.y + (bounds.height - icon) / 2,
            icon,
            icon,
        );
        draw_icon(
            painter,
            self.icon,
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
            Event::Hovered(inside) => {
                self.hover.set_target(f64::from(u8::from(inside)));
                Status::Ignored
            }
            Event::PointerPressed {
                button: PointerButton::Primary,
                ..
            } => {
                if let (Some(choose), false) = (self.choose.clone(), self.selected) {
                    cx.update(|app| choose(app));
                }
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.hover.step(seconds);
        let painted = (self.hover.value().clamp(0.0, 1.0) * 255.0).round() as u8;
        let change = Change::paint_if(&self.painted_hover, &painted);
        self.painted_hover = painted;
        Animation {
            change,
            running: !self.hover.is_settled(),
            ..Animation::IDLE
        }
    }
}
