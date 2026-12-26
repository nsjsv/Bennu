//! 右键菜单：在内容上按右键，在指针那里弹出一块菜单（菜单本身见 [`super::menu`]）。

use std::rc::Rc;

use tondo::{Key, KeyInput, PointerButton, PopupSide};

use super::content::Content;
use super::menu::{keyed_menu_panel, MenuKeys};
use super::menu_item::MenuItem;
use crate::element::Element;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{
    newer, Anchor, Change, Children, Event, EventCx, LayoutCx, Leaving, Status, Widget,
};

type Items<S> = Rc<dyn Fn(&S) -> Vec<MenuItem<S>>>;
type OpenAction<S> = Rc<dyn Fn(&mut S)>;

/// 右键菜单：在 `content` 上按右键，在指针那里弹出 `items` 给的菜单。
pub struct ContextMenu<S: 'static> {
    content: Content<S>,
    items: Items<S>,
    on_open: Option<OpenAction<S>>,
    on_close: Option<OpenAction<S>>,
    keys: Option<MenuKeys<S>>,
    open: Option<Open>,
    /// 第几次打开：在别处再点右键是新的一块菜单（新的面、重新淡入），不是把原来那块挪过去。
    opened: u32,
}

/// 开着的菜单。
#[derive(Clone, Copy)]
struct Open {
    /// 弹在哪（逻辑像素，相对自己左上角）。
    at: (f32, f32),
    /// 键盘打开的：第一项先亮着。
    by_keys: bool,
}

/// `items` 在打开时才调：列表里每一行都挂一个右键菜单，没打开的不必每次都生成一遍菜单。
pub fn context_menu<S: 'static>(
    content: impl Into<Element<S>>,
    items: impl Fn(&S) -> Vec<MenuItem<S>> + 'static,
) -> ContextMenu<S> {
    ContextMenu {
        content: Content::new(content),
        items: Rc::new(items),
        on_open: None,
        on_close: None,
        keys: None,
        open: None,
        opened: 0,
    }
}

impl<S: 'static> ContextMenu<S> {
    /// 每次打开时先做的事：菜单里有要现读的内容（选中的有哪些标签）。
    pub fn on_open(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_open = Some(Rc::new(action));
        self
    }

    /// 菜单收起以后做的事：点了哪一项（那一项的事先做）、在外面点了一下、按了 Esc、跟着底下的内容一起没了，还有没东西
    /// 可弹的那次。
    pub fn on_close(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_close = Some(Rc::new(action));
        self
    }

    /// 菜单里这一下当哪个键用（用字母当方向键的人）；`None` 是照键本来的意思。
    pub fn keys(mut self, keys: impl Fn(&S, &KeyInput) -> Option<Key> + 'static) -> Self {
        self.keys = Some(Rc::new(keys));
        self
    }

    fn panel(&self, app: &S) -> Option<Element<S>> {
        let Open {
            at: (x, y),
            by_keys,
        } = self.open?;
        let anchor = Anchor {
            area: Some((x, y, 0.0, 0.0)),
            side: PopupSide::Below,
        };
        let panel = keyed_menu_panel((self.items)(app), anchor, by_keys, self.keys.clone());
        Some(panel.key(self.opened))
    }

    fn closed(&self, cx: &mut EventCx<'_, S>) {
        if let Some(action) = self.on_close.clone() {
            cx.update(|app| action(app));
        }
    }

    /// 在窗口里的 `(x, y)` 打开。
    fn open(&mut self, (x, y): (f64, f64), by_keys: bool, cx: &mut EventCx<'_, S>) {
        if let Some(action) = self.on_open.clone() {
            cx.update(|app| action(app));
        }
        // 这里没有能做的事：不弹一块空的。
        if (self.items)(cx.app()).is_empty() {
            self.closed(cx);
            return;
        }
        let (bounds, scale) = (cx.bounds(), cx.scale());
        self.opened += 1;
        self.open = Some(Open {
            at: (
                (x - f64::from(bounds.x)) as f32 / scale,
                (y - f64::from(bounds.y)) as f32 / scale,
            ),
            by_keys,
        });
        cx.invalidate(Change::LAYOUT);
    }
}

impl<S: 'static> Widget<S> for ContextMenu<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: ContextMenu<S> = newer(newer_widget);
        self.content = incoming.content;
        self.items = incoming.items;
        self.on_open = incoming.on_open;
        self.on_close = incoming.on_close;
        self.keys = incoming.keys;
        Change::NONE
    }

    fn children(&mut self, app: &S) -> Children<S> {
        Children::New(
            [Some(self.content.take()), self.panel(app)]
                .into_iter()
                .flatten()
                .collect(),
        )
    }

    fn leave(&mut self) -> Leaving<S> {
        match self.open.take() {
            Some(_) => Leaving::closing_menu(self.on_close.clone()),
            None => Leaving::nothing(),
        }
    }

    fn frame(&self) -> Frame {
        self.content.frame()
    }

    /// 包着的是钉在滚动区上的（列头）：滚动区按直接的子控件认谁不跟着滚、不裁掉，包着它的这一层也得钉住。
    fn pinned(&self) -> bool {
        self.content.pinned()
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
                self.open((x, y), false, cx);
                Status::Handled
            }
            Event::MenuKey { x, y } => {
                self.open((x, y), true, cx);
                Status::Handled
            }
            Event::Dismiss => {
                if self.open.take().is_some() {
                    self.closed(cx);
                }
                cx.invalidate(Change::LAYOUT);
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }
}

crate::into_element!(generic ContextMenu);
