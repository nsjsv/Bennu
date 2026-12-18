//! 指针停在哪一项上：悬停那块跟着指针滑过去；要知道的应用（[`List::on_hover`]，停靠栏跟着显示指针停着的那一项）
//! 换了一项时听一声。

use std::rc::Rc;

use super::List;
use crate::widget::{Change, Event, EventCx};

pub(super) type HoverAction<S> = Rc<dyn Fn(&mut S, Option<usize>)>;

impl<S: 'static> List<S> {
    /// 指针换到了另一项上（`None` 是离开了列表、停在空白处）。内容在不动的指针底下滚过去时不报，指针再一动就报。
    pub fn on_hover(mut self, action: impl Fn(&mut S, Option<usize>) + 'static) -> Self {
        self.on_hover = Some(Rc::new(action));
        self
    }

    /// 悬停那块跟着指针：先记下指针，不拦着别的处理。
    pub(super) fn track_pointer(&mut self, event: &Event, cx: &mut EventCx<'_, S>) {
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
            cx.update(move |app| action(app, under));
        }
    }
}
