//! 整块淡一些：子控件照常排、照常接输入，画出来乘上一个不透明度（剪切了还没粘贴的文件、被忽略的文件）。换了浓淡慢慢变过去：
//! 有时淡有时不淡的一直包着，不淡时给 1。

use tondo::{Spring, SpringParams};

use crate::element::Element;
use crate::units::{Constraints, Extent};
use crate::widget::{newer, Animation, Change, Children, LayoutCx, Widget};

pub struct Faded<S: 'static> {
    content: Option<Element<S>>,
    /// 0（看不见）到 1（原样）。
    opacity: Spring,
    /// 排版时用的浓淡，按 1/255 取整：差得看不出来时不重画。
    painted: f32,
}

/// `content` 画出来乘上 `opacity`（0 到 1）。
pub fn faded<S: 'static>(content: impl Into<Element<S>>, opacity: f32) -> Faded<S> {
    let opacity = Spring::new(f64::from(opacity.clamp(0.0, 1.0)), SpringParams::FADE);
    Faded {
        content: Some(content.into()),
        painted: visible_step(&opacity),
        opacity,
    }
}

fn visible_step(opacity: &Spring) -> f32 {
    ((opacity.value() * 255.0).round() / 255.0) as f32
}

impl<S: 'static> Widget<S> for Faded<S> {
    /// 只摆子控件，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Faded<S> = newer(newer_widget);
        self.content = incoming.content;
        let opacity = incoming.opacity.target();
        if opacity == self.opacity.target() {
            return Change::NONE;
        }
        self.opacity.set_target(opacity);
        Change::ANIMATE
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        match self.content.take() {
            Some(content) => Children::New(vec![content]),
            None => Children::Keep,
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let Some(&content) = cx.children().first() else {
            return Extent::ZERO;
        };
        let extent = cx.measure(content, constraints);
        cx.place(content, 0.0, 0.0);
        cx.fade(content, self.painted);
        extent
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.opacity.step(seconds);
        let opacity = visible_step(&self.opacity);
        let change = Change::layout_if(&self.painted, &opacity);
        self.painted = opacity;
        Animation {
            change,
            running: !self.opacity.is_settled(),
            ..Animation::IDLE
        }
    }
}

crate::into_element!(generic Faded);
