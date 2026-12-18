//! 点了弹出一块菜单的按钮（搜索的筛选条：范围、类型、时间）：菜单贴在按钮下面，至少和按钮一样宽。按钮长什么样
//! 由应用给（图标加字）；悬停底是窗口的那一块。

use std::rc::Rc;

use tondo::{Key, PointerButton, PopupSide, Rect};

use super::menu::menu_panel;
use super::menu_item::MenuItem;
use crate::element::Element;
use crate::glow::Spot;
use crate::theme::Theme;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{newer, Anchor, Change, Children, Event, EventCx, LayoutCx, Status, Widget};

type Items<S> = Rc<dyn Fn(&S) -> Vec<MenuItem<S>>>;

pub struct MenuButton<S: 'static> {
    content: Option<Element<S>>,
    content_frame: Frame,
    items: Items<S>,
    open: bool,
    /// 键盘打开的：先高亮第一项。
    by_keys: bool,
    /// 第几次打开：每次是新的一块菜单（重新淡入）。
    opened: u32,
}

/// 点 `content` 弹出 `items` 给的菜单；`items` 打开时才调。
pub fn menu_button<S: 'static>(
    content: impl Into<Element<S>>,
    items: impl Fn(&S) -> Vec<MenuItem<S>> + 'static,
) -> MenuButton<S> {
    MenuButton {
        content: Some(content.into()),
        content_frame: Frame::default(),
        items: Rc::new(items),
        open: false,
        by_keys: false,
        opened: 0,
    }
}

impl<S: 'static> MenuButton<S> {
    fn panel(&self, app: &S) -> Option<Element<S>> {
        let anchor = Anchor {
            area: None,
            side: PopupSide::Below,
        };
        self.open
            .then(|| menu_panel((self.items)(app), anchor, self.by_keys).key(self.opened))
    }

    fn open(&mut self, by_keys: bool, cx: &mut EventCx<'_, S>) {
        self.opened += 1;
        self.open = true;
        self.by_keys = by_keys;
        cx.invalidate(Change::LAYOUT);
    }
}

impl<S: 'static> Widget<S> for MenuButton<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: MenuButton<S> = newer(newer_widget);
        self.content = incoming.content;
        self.items = incoming.items;
        Change::NONE
    }

    fn children(&mut self, app: &S) -> Children<S> {
        let content = self.content.take().expect("每份新描述都带着内容");
        self.content_frame = content.widget.frame();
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

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let content = cx.children()[0];
        let size = cx.measure(content, constraints);
        cx.place(content, 0.0, 0.0);
        let panel = self.panel(cx.app());
        cx.set_float(panel);
        size
    }

    fn hover_spot(&self, bounds: Rect, scale: f32, theme: &Theme) -> Option<Spot> {
        Some(Spot::filling(bounds, theme.radius.control, scale))
    }

    fn focusable(&self) -> bool {
        true
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        match event {
            Event::PointerPressed {
                button: PointerButton::Primary,
                ..
            } => {
                match self.open {
                    true => {
                        self.open = false;
                        cx.invalidate(Change::LAYOUT);
                    }
                    false => self.open(false, cx),
                }
                Status::Handled
            }
            Event::Key(input)
                if !self.open
                    && (matches!(input.key, Key::Enter | Key::Down)
                        || input.text.as_deref() == Some(" ")) =>
            {
                self.open(true, cx);
                Status::Handled
            }
            Event::Dismiss => {
                self.open = false;
                cx.invalidate(Change::LAYOUT);
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }
}

crate::into_element!(generic MenuButton);
