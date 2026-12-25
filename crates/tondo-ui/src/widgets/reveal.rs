//! 跟在旁边、时有时无的东西（输入框改过没交时后面的 ✓、展开的子菜单那一块）：出现时它占的地方连同前面的间距从零
//! 撑开，旁边占满的控件跟着让开，它贴着让开的那道边一起滑进来、冲过头一点再弹回（和打勾一样 Q 弹），走到一半就不
//! 透明了；收起时平平地滑出去，后一半才淡掉。只横着撑开；竖着的见 [`super::unfold`]。
//!
//! 收起时应用已经不再描述它，这里留着原来那棵子树照原样滑出去，期间点不到、Tab 不到（[`LayoutCx::inert`]）；收好了
//! 就从树里拿掉，读屏软件不会落到看不见的东西上。
//!
//! 原来它待在最后的位置不动、被让开的边扫出来，一下撑开一大截、0.2 秒就完，用户说「动画很生硬」（2026-12-15）。

use tondo::Spring;

use super::jelly::BOUNCE;
use super::press::GLIDE;

use crate::element::Element;
use crate::units::{Constraints, Extent};
use crate::widget::{newer, Animation, Change, Children, Edge, LayoutCx, Overflow, Widget};

pub struct Reveal<S: 'static> {
    shown: bool,
    content: Option<Element<S>>,
    /// 前面的间距（逻辑像素）：跟着一起撑开，收好时一点不占，旁边的控件不会先跳一下。
    gap: f32,
    /// 0 → 1：撑开了几成。出来时冲过头，会大过 1。
    open: Spring,
    /// 上次排版量到的间距、内容多宽（物理像素）：推动画时按它算这一帧看得出的样子。
    span: (f32, f32),
    /// 排的、画的都照它：弹簧挪了不到一个像素、一档浓淡时不重排。
    painted: Look,
}

/// 看得出的样子：占多宽、内容离左边多远（整像素）、多浓（按 1/255）。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Look {
    width: i32,
    offset: i32,
    alpha: u8,
}

/// 有 `content` 时横着撑开露出来，`None` 时收起来。刚出现时（窗口打开时就改过没交）直接是那个样子。
pub fn reveal<S: 'static>(content: Option<Element<S>>) -> Reveal<S> {
    let shown = content.is_some();
    Reveal {
        shown,
        content,
        gap: 0.0,
        open: Spring::new(f64::from(u8::from(shown)), GLIDE),
        span: (0.0, 0.0),
        painted: Look::default(),
    }
}

impl<S: 'static> Reveal<S> {
    /// 和前面的东西隔开多远（逻辑像素）。放在不加间距的一排里，间距由它带着撑开、收起。
    pub fn gap(mut self, logical: f32) -> Self {
        self.gap = logical;
        self
    }

    /// 开着、正在开、正在收：看得见，要子控件。
    fn present(&self) -> bool {
        self.shown || self.painted.width > 0
    }

    fn look(&self) -> Look {
        let open = self.open.value().max(0.0) as f32;
        let (gap, content) = self.span;
        Look {
            width: ((gap + content) * open).round() as i32,
            // 贴着让开的那道边：边挪到哪它跟到哪，从后面滑进来。
            offset: (gap * open).round() as i32,
            alpha: ((2.0 * open).min(1.0) * 255.0).round() as u8,
        }
    }
}

impl<S: 'static> Widget<S> for Reveal<S> {
    /// 只摆子控件，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Reveal<S> = newer(newer_widget);
        let mut change = Change::layout_if(&self.gap, &incoming.gap);
        if incoming.shown != self.shown {
            self.open.retune(match incoming.shown {
                true => BOUNCE,
                false => GLIDE,
            });
            self.open.set_target(f64::from(u8::from(incoming.shown)));
            change |= Change::ANIMATE | Change::LAYOUT;
        }
        self.shown = incoming.shown;
        self.gap = incoming.gap;
        self.content = incoming.content;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        match self.content.take() {
            Some(content) => Children::New(vec![content]),
            None => Children::Keep,
        }
    }

    fn overflow(&self) -> Overflow {
        // 没撑开时裁掉还在外面的那截（后面紧跟着别的按钮）；撑开了（冲过头时也是）不裁，按钮松开时弹出去的那一点
        // 照样画。
        let (gap, content) = self.span;
        match (self.painted.width as f32) < (gap + content).round() {
            true => Overflow::Cut(Edge::Right),
            false => Overflow::Visible,
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let children = cx.children();
        // 先说它在退场再排，见 `unfold`。
        if let Some(content) = children.first() {
            cx.inert(*content, !self.shown);
        }
        let natural = children
            .first()
            .map(|content| cx.measure(*content, constraints));
        if let Some(natural) = natural {
            self.span = (cx.px(self.gap), natural.width);
        }
        self.painted = self.look();
        // 收到一个像素都不占了：这就拿掉，不等下一次排版（之后可能再没有看得出的变化来排版）。
        let (Some(natural), true) = (natural, self.present()) else {
            if !children.is_empty() {
                cx.set_children(Vec::new());
            }
            return Extent::ZERO;
        };
        let content = children[0];
        cx.place(content, self.painted.offset as f32, 0.0);
        cx.fade(content, f32::from(self.painted.alpha) / 255.0);
        Extent::new(self.painted.width as f32, natural.height)
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.open.step(seconds);
        Animation {
            change: Change::layout_if(&self.painted, &self.look()),
            running: !self.open.is_settled(),
            ..Animation::IDLE
        }
    }
}

crate::into_element!(generic Reveal);
