//! 能原地改的字（文件名）：改的时候输入框浮在它上面，框里的字对着原来的字，比原来长也不挤旁边的、不被格子裁掉。
//! 开不开由应用定；框来了淡入、走了淡掉，原来的字跟着让开、回来。
//!
//! 已经只选中它一个时再点一下它，过了双击的间隔没做别的，就做 [`InPlace::on_pressed_again`]：等多久、什么算做了
//! 别的由外面的列表管（[`super::list`]），这里只标出要点在哪一块上。

use std::rc::Rc;

use tondo::Painter;

use super::appear::{Appear, Appearance};
use super::content::Content;
use super::layout::container;
use super::text_block::paragraph;
use super::text_input::{TextInput, FOLDED_PADDING};
use super::unfold::unfold;
use crate::element::Element;
use crate::theme::{TextSize, Tone};
use crate::units::{fill, Align, Constraints, Edges, Extent, Frame};
use crate::widget::{
    newer, Animation, Change, Children, Event, EventCx, Layer, LayoutCx, PaintCx, PressAgain,
    Status, Widget,
};

const SHADOW_SIGMA: f32 = 10.0;
const SHADOW_OFFSET: f32 = 3.0;

pub struct InPlace<S: 'static> {
    content: Content<S>,
    /// 新描述带来的输入框和它下面写的原因，交给树以后就空了。
    editor: Option<(TextInput<S>, Option<String>)>,
    open: bool,
    align: Align,
    on_pressed_again: Option<PressAgain<S>>,
    appear: Appear,
    painted: Appearance,
}

pub fn in_place<S: 'static>(content: impl Into<Element<S>>) -> InPlace<S> {
    InPlace {
        content: Content::new(content),
        editor: None,
        open: false,
        align: Align::Start,
        on_pressed_again: None,
        appear: Appear::hidden(),
        painted: Appearance::HIDDEN,
    }
}

impl<S: 'static> InPlace<S> {
    /// 正在改：`input`（[`crate::folded_input`]）浮在字上面，改成的不能用时 `problem` 在它下面写明为什么。
    pub fn editing(mut self, input: TextInput<S>, problem: Option<String>) -> Self {
        self.editor = Some((input, problem));
        self.open = true;
        self.appear.come();
        self
    }

    /// 框比字宽时往哪边长：靠左的往右，居中的往两边。
    pub fn align(mut self, align: Align) -> Self {
        self.align = align;
        self
    }

    pub fn on_pressed_again(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_pressed_again = Some(Rc::new(action));
        self
    }

    /// 开着、还在淡掉：看得见。
    fn present(&self) -> bool {
        self.open || self.painted != Appearance::HIDDEN
    }

    fn panel(&self, content: Option<[Element<S>; 2]>) -> Element<S> {
        Element::new(Panel {
            content,
            align: self.align,
        })
    }
}

impl<S: 'static> Widget<S> for InPlace<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: InPlace<S> = newer(newer_widget);
        let mut change = Change::NONE;
        if incoming.open != self.open {
            match incoming.open {
                true => self.appear.come(),
                false => self.appear.leave(),
            }
            change |= Change::ANIMATE | Change::LAYOUT;
        }
        self.open = incoming.open;
        self.content = incoming.content;
        self.editor = incoming.editor;
        self.align = incoming.align;
        self.on_pressed_again = incoming.on_pressed_again;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let content = self.content.take();
        let editor = self.editor.take().map(|(input, problem)| {
            let input = input.invalid(problem.is_some()).folded_align(self.align);
            [input.into(), unfold(problem.map(reason)).into()]
        });
        let panel = self.present().then(|| self.panel(editor));
        Children::New(std::iter::once(content).chain(panel).collect())
    }

    fn frame(&self) -> Frame {
        self.content.frame()
    }

    fn paints(&self) -> bool {
        false
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let content = cx.children()[0];
        let size = cx.measure(content, constraints);
        cx.place(content, 0.0, 0.0);
        cx.fade(content, 1.0 - self.painted.opacity());
        if let Some(panel) = cx.set_float(self.present().then(|| self.panel(None))) {
            cx.fade(panel, self.painted.opacity());
            cx.inert(panel, !self.open);
        }
        size
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.appear.step(seconds);
        let look = self.appear.look();
        let change = Change::layout_if(&self.painted, &look);
        self.painted = look;
        Animation {
            change,
            running: !self.appear.is_settled(),
            ..Animation::IDLE
        }
    }

    fn pressed_again(&self) -> Option<PressAgain<S>> {
        self.on_pressed_again.clone().filter(|_| !self.open)
    }
}

crate::into_element!(generic InPlace);

/// 框下面那一行：为什么不能用。
fn reason<S: 'static>(problem: String) -> Element<S> {
    let (side, above) = FOLDED_PADDING;
    let line = paragraph(problem)
        .size(TextSize::Caption)
        .tone(Tone::Danger)
        .selectable(false);
    container(line)
        .padding(Edges::symmetric(above, side))
        .width(fill())
        .into()
}

/// 浮着的那一块：不透明的底，盖住下面的字。
struct Panel<S: 'static> {
    /// 描述带来的内容；排版时换样子的、收起时的那几份不带，里面的留着。
    content: Option<[Element<S>; 2]>,
    align: Align,
}

impl<S: 'static> Widget<S> for Panel<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Panel<S> = newer(newer_widget);
        let change = Change::layout_if(&self.align, &incoming.align);
        self.content = incoming.content;
        self.align = incoming.align;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        match self.content.take() {
            Some(content) => Children::New(content.into()),
            None => Children::Keep,
        }
    }

    fn layer(&self) -> Option<Layer> {
        Some(Layer::Over {
            align: self.align,
            inset: FOLDED_PADDING,
        })
    }

    fn reach(&self) -> f32 {
        SHADOW_SIGMA + SHADOW_OFFSET
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let [input, problem] = cx.children()[..] else {
            unreachable!("框里是输入框和下面那一行");
        };
        let size = cx.measure(input, constraints);
        cx.place(input, 0.0, 0.0);
        // 原因在框的宽度里折行，不把框撑宽。
        let below = Constraints {
            min: Extent::new(size.width, 0.0),
            max: Extent::new(size.width, constraints.max.height),
        };
        let line = cx.measure(problem, below);
        cx.place(problem, 0.0, size.height);
        Extent::new(size.width, size.height + line.height)
    }

    /// 按在空处不落到底下的条目上。
    fn event(&mut self, event: &Event, _cx: &mut EventCx<'_, S>) -> Status {
        match event {
            Event::PointerPressed { .. } => Status::Handled,
            _ => Status::Ignored,
        }
    }

    fn ground(&self) -> Option<Tone> {
        Some(Tone::Popover)
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let palette = &cx.theme.palette;
        let radius = cx.px(cx.theme.radius.control);
        let offset = cx.px(SHADOW_OFFSET).round() as i32;
        painter.draw_shadow(
            cx.bounds,
            offset,
            radius,
            cx.px(SHADOW_SIGMA),
            palette.shadow,
        );
        painter.fill_rounded_rect(cx.bounds, radius, palette.popover);
    }
}

crate::into_element!(generic Panel);
