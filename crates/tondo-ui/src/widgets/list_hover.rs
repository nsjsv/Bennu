//! 指针停在哪一项上：悬停那块跟着指针滑过去；要知道的应用（[`List::on_hover`]，停靠栏跟着显示指针停着的那一项）
//! 换了一项时听一声。中键按在一项上（在新标签里开）交给 [`List::on_middle_press`]。

use std::rc::Rc;

use tondo::PointerButton;

use super::List;
use crate::widget::{Change, Event, EventCx, Status};

pub(super) type HoverAction<S> = Rc<dyn Fn(&mut S, Option<usize>)>;
pub(super) type MiddleAction<S> = Rc<dyn Fn(&mut S, usize)>;

impl<S: 'static> List<S> {
    /// 指针换到了另一项上（`None` 是离开了列表、停在空白处）。内容在不动的指针底下滚过去时不报，指针再一动就报。
    pub fn on_hover(mut self, action: impl Fn(&mut S, Option<usize>) + 'static) -> Self {
        self.on_hover = Some(Rc::new(action));
        self
    }

    /// 中键按在第几项上（只给人看的项不算：[`List::inert`]）。空白处按不报。
    pub fn on_middle_press(mut self, action: impl Fn(&mut S, usize) + 'static) -> Self {
        self.on_middle_press = Some(Rc::new(action));
        self
    }

    /// 每个事件先看一眼的：指针挪到哪（悬停）、焦点来了走了、中键按在哪一项上（这个用掉事件）。
    pub(super) fn first_look(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        self.track_pointer(event, cx);
        if let Event::Focused(focused) = *event {
            self.focus_changed(focused, cx);
        }
        self.middle_press(event, cx)
    }

    fn middle_press(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        let (
            Event::PointerPressed {
                x,
                y,
                button: PointerButton::Middle,
            },
            Some(action),
        ) = (event, self.on_middle_press.clone())
        else {
            return Status::Ignored;
        };
        let Some(item) = self
            .item_under(self.to_content(cx, (*x, *y)))
            .filter(|item| self.inert.binary_search(item).is_err())
        else {
            return Status::Ignored;
        };
        let item = self.item(item);
        cx.update(move |app| action(app, item));
        Status::Handled
    }

    /// 悬停那块跟着指针：先记下指针，不拦着别的处理。
    fn track_pointer(&mut self, event: &Event, cx: &mut EventCx<'_, S>) {
        let under = match *event {
            Event::PointerMoved { x, y } => {
                let bounds = cx.bounds();
                self.pointer = Some((x - f64::from(bounds.x), y - f64::from(bounds.y)));
                let under = (y >= f64::from(bounds.y + self.pinned))
                    .then(|| self.item_under(self.to_content(cx, (x, y))))
                    .flatten();
                cx.invalidate(Change::ANIMATE);
                under
            }
            Event::Hovered(false) => {
                self.pointer = None;
                None
            }
            _ => return,
        };
        self.hover_over(under);
        if under == self.pointed {
            return;
        }
        self.pointed = under;
        if let Some(action) = self.on_hover.clone() {
            let under = under.map(|under| self.item(under));
            cx.update(move |app| action(app, under));
        }
    }
}
