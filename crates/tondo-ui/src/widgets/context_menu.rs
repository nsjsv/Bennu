//! 右键菜单：在内容上按右键，在指针那里弹出一块菜单（菜单本身见 [`super::menu`]）。

use std::rc::Rc;

use tondo::{PointerButton, PopupSide};

use super::menu::menu_panel;
use super::menu_item::MenuItem;
use crate::element::Element;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{newer, Anchor, Change, Children, Event, EventCx, LayoutCx, Status, Widget};

type Items<S> = Rc<dyn Fn(&S) -> Vec<MenuItem<S>>>;

/// 右键菜单：在 `content` 上按右键，在指针那里弹出 `items` 给的菜单。
pub struct ContextMenu<S: 'static> {
    content: Option<Element<S>>,
    content_frame: Frame,
    /// 包着的是钉在滚动区上的（列头）：滚动区按直接的子控件认谁不跟着滚、不裁掉，包着它的这一层也得钉住。
    content_pinned: bool,
    items: Items<S>,
    /// 开着：按下的位置（逻辑像素，相对自己左上角）。
    open_at: Option<(f32, f32)>,
    /// 第几次打开：在别处再点右键是新的一块菜单（新的面、重新淡入），不是把原来那块挪过去。
    opened: u32,
}

/// `items` 在打开时才调：列表里每一行都挂一个右键菜单，没打开的不必每次都生成一遍菜单。
pub fn context_menu<S: 'static>(
    content: impl Into<Element<S>>,
    items: impl Fn(&S) -> Vec<MenuItem<S>> + 'static,
) -> ContextMenu<S> {
    ContextMenu {
        content: Some(content.into()),
        content_frame: Frame::default(),
        content_pinned: false,
        items: Rc::new(items),
        open_at: None,
        opened: 0,
    }
}

impl<S: 'static> ContextMenu<S> {
    fn panel(&self, app: &S) -> Option<Element<S>> {
        let (x, y) = self.open_at?;
        let anchor = Anchor {
            area: Some((x, y, 0.0, 0.0)),
            side: PopupSide::Below,
        };
        Some(menu_panel((self.items)(app), anchor, false).key(self.opened))
    }
}

impl<S: 'static> Widget<S> for ContextMenu<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: ContextMenu<S> = newer(newer_widget);
        self.content = incoming.content;
        self.items = incoming.items;
        Change::NONE
    }

    fn children(&mut self, app: &S) -> Children<S> {
        let content = self.content.take().expect("每份新描述都带着内容");
        self.content_frame = content.widget.frame();
        self.content_pinned = content.widget.pinned();
        Children::New(
            [Some(content), self.panel(app)]
                .into_iter()
                .flatten()
                .collect(),
        )
    }

    fn frame(&self) -> Frame {
        self.content_frame
    }

    fn pinned(&self) -> bool {
        self.content_pinned
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let content = cx.children()[0];
        let size = cx.measure(content, constraints);
        cx.place(content, 0.0, 0.0);
        let panel = self.panel(cx.app());
        cx.set_float(panel);
        size
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        match *event {
            Event::PointerPressed {
                x,
                y,
                button: PointerButton::Secondary,
            } => {
                let (bounds, scale) = (cx.bounds(), cx.scale());
                self.opened += 1;
                self.open_at = Some((
                    (x - f64::from(bounds.x)) as f32 / scale,
                    (y - f64::from(bounds.y)) as f32 / scale,
                ));
                cx.invalidate(Change::LAYOUT);
                Status::Handled
            }
            Event::MenuKey { x, y } => {
                let (bounds, scale) = (cx.bounds(), cx.scale());
                self.opened += 1;
                self.open_at = Some((
                    (x - f64::from(bounds.x)) as f32 / scale,
                    (y - f64::from(bounds.y)) as f32 / scale,
                ));
                cx.invalidate(Change::LAYOUT);
                Status::Handled
            }
            Event::Dismiss => {
                self.open_at = None;
                cx.invalidate(Change::LAYOUT);
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }
}

crate::into_element!(generic ContextMenu);
