//! 按钮下面弹出的一小块（要打字的筛选：自定义后缀、自定义大小）：在窗口里盖住下面的东西，里面的输入框照常拿
//! 键盘、Tab 在里面走。开不开由应用定；在它外面按了交给应用收起（[`Popover::on_dismiss`]），里面的输入框按回车、
//! Esc 收不收也由应用接着定。

use std::rc::Rc;

use tondo::Painter;

use crate::element::Element;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{
    newer, Change, Children, Event, EventCx, Layer, LayoutCx, PaintCx, Status, Widget,
};

/// 尺寸（逻辑像素）。
const PADDING: f32 = 12.0;
const SHADOW_SIGMA: f32 = 12.0;
const SHADOW_OFFSET: f32 = 4.0;

type DismissAction<S> = Rc<dyn Fn(&mut S)>;

pub struct Popover<S: 'static> {
    /// 新描述带来的按钮、面板里的东西，交给树以后就空了。
    anchor: Option<Element<S>>,
    /// 按钮要多大：父控件排版时问的是这个节点。
    anchor_frame: Frame,
    panel: Option<Element<S>>,
    on_dismiss: Option<DismissAction<S>>,
}

/// 在 `anchor`（筛选按钮）下面弹出 `panel`；`None` 是收着。
pub fn popover<S: 'static>(anchor: impl Into<Element<S>>, panel: Option<Element<S>>) -> Popover<S> {
    Popover {
        anchor: Some(anchor.into()),
        anchor_frame: Frame::default(),
        panel,
        on_dismiss: None,
    }
}

impl<S: 'static> Popover<S> {
    /// 开着时在面板外面按了指针。
    pub fn on_dismiss(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(action));
        self
    }
}

impl<S: 'static> Widget<S> for Popover<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Popover<S> = newer(newer_widget);
        self.anchor = incoming.anchor;
        self.panel = incoming.panel;
        self.on_dismiss = incoming.on_dismiss;
        // 按钮、面板都是子控件，各自看换了什么；自己不画。
        Change::NONE
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let anchor = self.anchor.take().expect("每份新描述都带着按钮");
        self.anchor_frame = anchor.widget.frame();
        let panel = self.panel.take().map(|content| {
            Element::new(Panel {
                content: Some(content),
            })
        });
        Children::New(std::iter::once(anchor).chain(panel).collect())
    }

    fn frame(&self) -> Frame {
        self.anchor_frame
    }

    fn paints(&self) -> bool {
        false
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let anchor = cx.children()[0];
        let size = cx.measure(anchor, constraints);
        cx.place(anchor, 0.0, 0.0);
        size
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        match (event, self.on_dismiss.clone()) {
            (Event::Dismiss, Some(dismiss)) => {
                cx.update(move |app| dismiss(app));
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }
}

crate::into_element!(generic Popover);

/// 面板本身：圆角的浮起一块，里面的东西四周留边。
struct Panel<S: 'static> {
    content: Option<Element<S>>,
}

impl<S: 'static> Widget<S> for Panel<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Panel<S> = newer(newer_widget);
        self.content = incoming.content;
        Change::NONE
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        Children::New(vec![self
            .content
            .take()
            .expect("每份新描述都带着面板里的东西")])
    }

    fn layer(&self) -> Option<Layer> {
        Some(Layer::Dropdown)
    }

    fn reach(&self) -> f32 {
        SHADOW_SIGMA + SHADOW_OFFSET
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let content = cx.children()[0];
        let padding = cx.px(PADDING).round();
        let size = cx.measure(content, constraints.shrink(2.0 * padding, 2.0 * padding));
        cx.place(content, padding, padding);
        constraints.fit(
            Frame::default(),
            Extent::new(size.width + 2.0 * padding, size.height + 2.0 * padding),
            cx.scale(),
        )
    }

    /// 面板是一整块：按在空处不落到底下的东西上（底下可能是能拖动窗口的标题栏）。
    fn event(&mut self, event: &Event, _cx: &mut EventCx<'_, S>) -> Status {
        match event {
            Event::PointerPressed { .. } => Status::Handled,
            _ => Status::Ignored,
        }
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let (bounds, palette) = (cx.bounds, &cx.theme.palette);
        let radius = cx.px(cx.theme.radius.popover);
        let offset = cx.px(SHADOW_OFFSET).round() as i32;
        painter.draw_shadow(bounds, offset, radius, cx.px(SHADOW_SIGMA), palette.shadow);
        painter.fill_rounded_rect(bounds, radius, palette.popover);
    }
}

crate::into_element!(generic Panel);
