//! 一排栏里的一格：开的时候从左边那一栏底下像抽屉一样拉出来，收的时候推回去。收着的应用已经不再描述，里面留着原来那一栏，
//! 停在收之前的样子，推回去了才拿掉。

use tondo::{Spring, SpringParams};

use crate::element::{hash_key, Element};
use crate::units::{fill, Constraints, Extent, Frame};
use crate::widget::{newer, Change, Children, LayoutCx, Overflow, Widget};

/// 一格占一页的几成、拉出来了几成。
pub(super) struct Drawer {
    pub(super) share: f32,
    open: Spring,
}

impl Drawer {
    pub(super) fn open(share: f32) -> Self {
        Self {
            share,
            open: Spring::new(1.0, SpringParams::REARRANGE),
        }
    }

    pub(super) fn opening(share: f32) -> Self {
        let mut drawer = Self {
            share,
            open: Spring::new(0.0, SpringParams::REARRANGE),
        };
        drawer.open.set_target(1.0);
        drawer
    }

    /// 应用描述着它：没拉到头的接着拉。
    pub(super) fn wanted(&mut self, share: f32) {
        self.share = share;
        self.open.set_target(1.0);
    }

    pub(super) fn shut(&mut self) {
        self.open.set_target(0.0);
    }

    pub(super) fn open_at_once(&mut self) {
        self.open.jump_to(1.0);
    }

    pub(super) fn is_shut(&self) -> bool {
        self.open.is_settled() && self.open.value() == 0.0
    }

    /// 整栏宽 `width` 时露出来多宽。
    pub(super) fn drawn(&self, width: f32) -> f32 {
        (width * self.open.value() as f32).round()
    }

    pub(super) fn is_settled(&self) -> bool {
        self.open.is_settled()
    }

    pub(super) fn step(&mut self, seconds: f64) {
        self.open.step(seconds);
    }
}

pub(super) struct Slot<S: 'static> {
    /// 新描述带来的那一栏，交给树以后就空了；收着的没有。
    content: Option<Element<S>>,
    shut: bool,
    /// 第几次拉开：收到一半又拉开的是新的一栏，原来那一栏已经停住了。
    opened: u32,
}

pub(super) fn slot<S: 'static>(content: Element<S>) -> Element<S> {
    Element::new(Slot {
        content: Some(content),
        shut: false,
        opened: 0,
    })
}

/// 正推回去的一格：里面照原样留着。
pub(super) fn shut_slot<S: 'static>() -> Element<S> {
    Element::new(Slot {
        content: None,
        shut: true,
        opened: 0,
    })
}

impl<S: 'static> Widget<S> for Slot<S> {
    /// 只摆子控件，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Slot<S> = newer(newer_widget);
        let change = Change::layout_if(&self.shut, &incoming.shut);
        if self.shut && !incoming.shut {
            self.opened += 1;
        }
        self.shut = incoming.shut;
        self.content = incoming.content;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        match self.content.take() {
            Some(mut content) => {
                content.key = Some(hash_key(&(self.opened, content.key)));
                Children::New(vec![content])
            }
            None => Children::Keep,
        }
    }

    fn frame(&self) -> Frame {
        Frame {
            width: fill(),
            height: fill(),
        }
    }

    /// `constraints` 最窄是露出来的那么宽，最宽是整栏那么宽：里面一直按整栏排，拉的时候只挪不重排。
    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let content = cx.children()[0];
        if self.shut {
            cx.freeze(content);
        }
        let shown = constraints.min;
        let whole = constraints.max.width;
        cx.measure(content, Constraints::tight(whole, shown.height));
        cx.place(content, shown.width - whole, 0.0);
        shown
    }

    fn overflow(&self) -> Overflow {
        Overflow::Clip
    }
}

crate::into_element!(generic Slot);
