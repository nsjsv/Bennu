//! 跟着一项出现、收起的几行（展开的编辑区、录键时下面多出的一行、选了「自定义」才有的输入框）：展开时占的高度连同
//! 前面的间距从零撑开，下面整页跟着往下让，内容贴着撑开的下边从上面那一行底下滑出来，走到一半就不透明；收起反过来，
//! 后一半才淡掉。
//!
//! 收起时应用已经不再描述内容（主窗口的状态里没了），这里留着原来那棵子树照原样缩回去，期间点不到、Tab 不到
//! （[`LayoutCx::inert`]）；收好了从树里拿掉。收到一半又展开，接着用那棵子树从现在的高度往回走。
//!
//! 不冲过头：展开把下面整页往下推，冲过头的话整页跟着晃（换位置的条目也不冲过头，见 [`SpringParams::REARRANGE`]）。

use tondo::{Spring, SpringParams};

use crate::element::Element;
use crate::units::{Constraints, Extent, Frame, Length};
use crate::widget::{newer, Animation, Change, Children, Edge, LayoutCx, Overflow, Widget};

pub struct Unfold<S: 'static> {
    shown: bool,
    /// 新描述带来的内容；收起时没有，留着树上原来那棵。
    content: Option<Element<S>>,
    content_frame: Frame,
    /// 前面的间距（逻辑像素）：跟着一起撑开，收好时一点不占，前后两行之间不多出一道缝。
    gap: f32,
    /// 0 → 1：撑开了几成。
    open: Spring,
    /// 上次排版量到的间距、内容多高（物理像素）：推动画时按它算这一帧看得出的样子。
    span: (f32, f32),
    /// 排的、画的都照它：弹簧挪了不到一个像素、一档浓淡时不重排。
    painted: Look,
}

/// 看得出的样子：占多高、内容离顶多远（整像素，滑出来时是负的）、多浓（按 1/255）。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Look {
    height: i32,
    offset: i32,
    alpha: u8,
}

/// 有 `content` 时竖着展开露出来，`None` 时收起来。刚出现时直接是那个样子（打开页面时已经展开的不从零长出来）。
pub fn unfold<S: 'static>(content: Option<Element<S>>) -> Unfold<S> {
    let shown = content.is_some();
    Unfold {
        shown,
        content_frame: content
            .as_ref()
            .map_or_else(Frame::default, |content| content.widget.frame()),
        content,
        gap: 0.0,
        open: Spring::new(f64::from(u8::from(shown)), SpringParams::REARRANGE),
        span: (0.0, 0.0),
        painted: Look::default(),
    }
}

impl<S: 'static> Unfold<S> {
    /// 和上面的东西隔开多远（逻辑像素）。放在不加间距的一列里，间距由它带着撑开、收起。
    pub fn gap(mut self, logical: f32) -> Self {
        self.gap = logical;
        self
    }

    /// 开着、正在开、正在收：看得见，要子控件。
    fn present(&self) -> bool {
        self.shown || self.painted.height > 0
    }

    fn look(&self) -> Look {
        let open = self.open.value().clamp(0.0, 1.0) as f32;
        let (gap, content) = self.span;
        let height = ((gap + content) * open).round();
        Look {
            height: height as i32,
            // 内容的底贴着撑开的下边：从上面那一行底下滑出来。
            offset: (height - content).round() as i32,
            alpha: ((2.0 * open).min(1.0) * 255.0).round() as u8,
        }
    }
}

impl<S: 'static> Widget<S> for Unfold<S> {
    /// 只摆子控件，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Unfold<S> = newer(newer_widget);
        let mut change = Change::layout_if(&self.gap, &incoming.gap);
        if incoming.shown != self.shown {
            self.open.set_target(f64::from(u8::from(incoming.shown)));
            change |= Change::ANIMATE | Change::LAYOUT;
        }
        self.shown = incoming.shown;
        self.gap = incoming.gap;
        if incoming.content.is_some() {
            self.content_frame = incoming.content_frame;
        }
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
            width: self.content_frame.width,
            height: Length::Hug,
        }
    }

    /// 撑到底了不裁：输入框的圈、悬停底画在里面的边上。
    fn overflow(&self) -> Overflow {
        let (gap, content) = self.span;
        match (self.painted.height as f32) < (gap + content).round() {
            true => Overflow::Cut(Edge::Top),
            false => Overflow::Visible,
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let children = cx.children();
        // 先说它在退场再排：里面开着的菜单这就收起，不拿现在的状态去问。
        if let Some(content) = children.first() {
            cx.inert(*content, !self.shown);
        }
        let natural = children.first().map(|content| {
            cx.measure(
                *content,
                Constraints {
                    min: Extent::new(constraints.min.width, 0.0),
                    max: Extent::new(constraints.max.width, f32::INFINITY),
                },
            )
        });
        if let Some(natural) = natural {
            self.span = (cx.px(self.gap), natural.height);
        }
        self.painted = self.look();
        // 收到一个像素都不占了：这就拿掉，不等下一次排版（之后可能再没有看得出的变化来排版）。
        let (Some(natural), true) = (natural, self.present()) else {
            if !children.is_empty() {
                cx.set_children(Vec::new());
            }
            return Extent::new(constraints.min.width, 0.0);
        };
        let content = children[0];
        cx.place(content, 0.0, self.painted.offset as f32);
        cx.fade(content, f32::from(self.painted.alpha) / 255.0);
        Extent::new(natural.width, self.painted.height as f32)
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

crate::into_element!(generic Unfold);
