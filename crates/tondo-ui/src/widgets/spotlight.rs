//! 找到的那一样亮一下（设置里搜到的一项）：刚出现时问应用找的是不是它，是就把自己滚到看得见，底下垫一层选中的淡底，
//! 停一会儿淡掉。只在出现时问：已经在眼前的要再亮一次，换一个 key 重新来。

use std::rc::Rc;
use std::time::Duration;

use tondo::{Painter, Rect, Spring, SpringParams};

use super::content::Content;
use crate::element::Element;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{
    newer, Animation, Change, Children, Event, EventCx, LayoutCx, PaintCx, Status, Widget,
};

/// 亮着多久才开始淡：滚过来的这一路也算在里面。
const HOLD: Duration = Duration::from_millis(1100);

type Sought<S> = Rc<dyn Fn(&S) -> bool>;

pub struct Spotlight<S: 'static> {
    content: Content<S>,
    sought: Sought<S>,
    /// 底的上下各比内容多出多少（逻辑像素）。
    spill: f32,
    state: Light,
}

enum Light {
    /// 还没问过。
    Unasked,
    /// 找的是它，还没说要滚过来。
    Due,
    /// 亮着、正淡掉，画出来是几档浓（0 到 255）。
    Lit {
        wash: Spring,
        painted: u8,
    },
    Out,
}

/// `content` 刚出现时 `sought` 说找的是它，就滚到看得见、亮一下。
pub fn spotlight<S: 'static>(
    content: impl Into<Element<S>>,
    sought: impl Fn(&S) -> bool + 'static,
) -> Spotlight<S> {
    Spotlight {
        content: Content::new(content),
        sought: Rc::new(sought),
        spill: 0.0,
        state: Light::Unasked,
    }
}

impl<S: 'static> Spotlight<S> {
    /// 内容自己上下不留白时（一组，头一行就是小标题），底往上下各多垫 `spill`，不贴着字。
    pub fn spill(mut self, spill: f32) -> Self {
        self.spill = spill;
        self
    }
}

impl<S: 'static> Widget<S> for Spotlight<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Spotlight<S> = newer(newer_widget);
        self.content = incoming.content;
        self.sought = incoming.sought;
        self.spill = incoming.spill;
        Change::NONE
    }

    fn children(&mut self, app: &S) -> Children<S> {
        if let Light::Unasked = self.state {
            self.state = match (self.sought)(app) {
                true => Light::Due,
                false => Light::Out,
            };
        }
        Children::New(vec![self.content.take()])
    }

    fn frame(&self) -> Frame {
        self.content.frame()
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let content = cx.children()[0];
        let size = cx.measure(content, constraints);
        cx.place(content, 0.0, 0.0);
        size
    }

    fn reveal_area(&self, bounds: Rect) -> Option<Rect> {
        Some(bounds)
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let Light::Lit { painted, .. } = &self.state else {
            return;
        };
        let soft = cx.theme.palette.accent_soft;
        let alpha = soft.a * f32::from(*painted) / 255.0;
        let radius = cx.px(cx.theme.radius.row);
        let spill = cx.px(self.spill).round() as i32;
        let wash = Rect::new(
            cx.bounds.x,
            cx.bounds.y - spill,
            cx.bounds.width,
            cx.bounds.height + 2 * spill,
        );
        painter.fill_rounded_rect(wash, radius, soft.with_alpha(alpha));
    }

    fn reach(&self) -> f32 {
        self.spill
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        let (Event::Wake, Light::Lit { wash, .. }) = (event, &mut self.state) else {
            return Status::Ignored;
        };
        wash.set_target(0.0);
        cx.invalidate(Change::ANIMATE);
        Status::Handled
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        match &mut self.state {
            Light::Unasked | Light::Out => Animation::IDLE,
            Light::Due => {
                self.state = Light::Lit {
                    wash: Spring::new(1.0, SpringParams::FADE_OUT),
                    painted: 255,
                };
                Animation {
                    change: Change::PAINT | Change::REVEAL,
                    wake: Some(HOLD),
                    ..Animation::IDLE
                }
            }
            Light::Lit { wash, painted } => {
                wash.step(seconds);
                let look = (wash.value().clamp(0.0, 1.0) * 255.0).round() as u8;
                let change = Change::paint_if(painted, &look);
                *painted = look;
                let running = !wash.is_settled();
                if !running && look == 0 {
                    self.state = Light::Out;
                }
                Animation {
                    change,
                    running,
                    ..Animation::IDLE
                }
            }
        }
    }
}

crate::into_element!(generic Spotlight);
