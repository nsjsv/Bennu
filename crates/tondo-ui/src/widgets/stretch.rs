//! 横着变宽变窄的东西（搜索框）：说的宽变了，顺着走到新的宽，旁边的跟着让，不一下子跳过去。临时叫出来的从零拉开，
//! 走到一半就不透明；收起反过来。
//!
//! 收起时应用已经不再描述内容，这里留着原来那棵子树照原样收窄，期间点不到、Tab 不到（[`LayoutCx::inert`]）；收好了
//! 从树里拿掉。收到一半又叫出来，接着用那棵子树从现在的宽往回走。

use tondo::{Spring, SpringParams};

use crate::element::Element;
use crate::units::{Constraints, Extent, Frame, Length};
use crate::widget::{newer, Animation, Change, Children, LayoutCx, Widget};

pub struct Stretch<S: 'static> {
    shown: bool,
    /// 新描述带来的内容；收起时没有，留着树上原来那棵。
    content: Option<Element<S>>,
    content_height: Length,
    /// 全拉开时多宽（逻辑像素）。
    width: Spring,
    /// 0 → 1：拉开了几成。
    open: Spring,
    scale: f32,
    painted: Look,
}

/// 看得出的样子：多宽（整像素）、多浓（按 1/255）。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Look {
    width: i32,
    alpha: u8,
}

/// `content` 排成 `width`（逻辑像素）宽，给的地方不够时跟着变窄；`None` 时收到零。刚出现时直接是那个样子。
pub fn stretch<S: 'static>(content: Option<Element<S>>, width: f32) -> Stretch<S> {
    let shown = content.is_some();
    Stretch {
        shown,
        content_height: content
            .as_ref()
            .map_or_else(Length::default, |content| content.widget.frame().height),
        content,
        width: Spring::new(f64::from(width), SpringParams::REARRANGE),
        open: Spring::new(f64::from(u8::from(shown)), SpringParams::REARRANGE),
        scale: 1.0,
        painted: Look::default(),
    }
}

impl<S: 'static> Stretch<S> {
    /// 露着、正在拉开、正在收：看得见，要子控件。
    fn present(&self) -> bool {
        self.shown || self.painted.width > 0
    }

    fn look(&self) -> Look {
        let open = self.open.value().clamp(0.0, 1.0) as f32;
        Look {
            width: (self.width.value() as f32 * open * self.scale).round() as i32,
            alpha: ((2.0 * open).min(1.0) * 255.0).round() as u8,
        }
    }
}

impl<S: 'static> Widget<S> for Stretch<S> {
    /// 只摆子控件，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Stretch<S> = newer(newer_widget);
        let mut change = Change::NONE;
        if incoming.shown {
            let width = incoming.width.target();
            if !self.present() {
                self.width.jump_to(width);
            } else if width != self.width.target() {
                self.width.set_target(width);
                change |= Change::ANIMATE;
            }
            self.content_height = incoming.content_height;
        }
        if incoming.shown != self.shown {
            self.open.set_target(f64::from(u8::from(incoming.shown)));
            change |= Change::ANIMATE | Change::LAYOUT;
        }
        self.shown = incoming.shown;
        self.content = incoming.content;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        match self.content.take() {
            Some(content) => Children::New(vec![content]),
            None => Children::Keep,
        }
    }

    fn frame(&self) -> Frame {
        Frame {
            width: Length::Hug,
            height: self.content_height,
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        self.scale = cx.scale();
        self.painted = self.look();
        let content = cx.children().first().copied();
        // 收到零就拿掉；弹簧带着劲又冒出来一点时里面已经没有东西了，还是零。
        let (Some(content), true) = (content, self.present()) else {
            if content.is_some() {
                cx.set_children(Vec::new());
            }
            return Extent::new(0.0, constraints.min.height);
        };
        // 先说它在退场再排，见 `unfold`。
        cx.inert(content, !self.shown);
        let width = (self.painted.width as f32).min(constraints.max.width);
        let extent = cx.measure(
            content,
            Constraints {
                min: Extent::new(width, constraints.min.height),
                max: Extent::new(width, constraints.max.height),
            },
        );
        cx.place(content, 0.0, 0.0);
        cx.fade(content, f32::from(self.painted.alpha) / 255.0);
        extent
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.width.step(seconds);
        self.open.step(seconds);
        Animation {
            change: Change::layout_if(&self.painted, &self.look()),
            running: !(self.width.is_settled() && self.open.is_settled()),
            ..Animation::IDLE
        }
    }
}

crate::into_element!(generic Stretch);
