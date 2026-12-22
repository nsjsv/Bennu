//! 换成另一样东西时淡入（文件区从列表换成分栏）：旧的马上拿掉，不留着淡出：它还照着换之前的应用状态生成，
//! 应用这时已经变了。换没换按内容的 key 认；头一次画出来的不淡入。

use super::appear::{Appear, Appearance};
use super::content::Content;
use crate::element::{Element, Key};
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{newer, Animation, Change, Children, LayoutCx, Widget};

pub struct FadeIn<S: 'static> {
    key: Option<Key>,
    content: Content<S>,
    appear: Appear,
    painted: Appearance,
}

/// `content` 换了 key 就淡入。
pub fn fade_in<S: 'static>(content: Element<S>) -> FadeIn<S> {
    let appear = Appear::shown();
    FadeIn {
        key: content.key,
        content: Content::new(content),
        painted: appear.look(),
        appear,
    }
}

impl<S: 'static> Widget<S> for FadeIn<S> {
    /// 只摆子控件，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: FadeIn<S> = newer(newer_widget);
        self.content = incoming.content;
        if incoming.key == self.key {
            return Change::NONE;
        }
        self.key = incoming.key;
        self.appear = Appear::hidden();
        self.appear.come();
        self.painted = self.appear.look();
        Change::ANIMATE | Change::LAYOUT
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        Children::New(vec![self.content.take()])
    }

    fn frame(&self) -> Frame {
        self.content.frame()
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let content = cx.children()[0];
        let size = cx.measure(content, constraints);
        cx.place(content, 0.0, 0.0);
        cx.fade(content, self.painted.opacity());
        size
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.appear.step(seconds);
        let look = self.appear.look();
        let change = Change::layout_if(&self.painted.opacity(), &look.opacity());
        self.painted = look;
        Animation {
            change,
            running: !self.appear.is_settled(),
            ..Animation::IDLE
        }
    }
}

crate::into_element!(generic FadeIn);
