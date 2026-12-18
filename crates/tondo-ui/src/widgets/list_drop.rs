//! 文件能放进某几项的列表（文件夹那几行、那几格）：拖着文件停在能放进去的一项上，悬停那块换成强调色的样子
//! 滑过去；放下了交给应用。停在别的项、空白、列头上不接，交给外面（放进列表列的那个文件夹）。在一项上停半秒
//! 那一项打开（[`List::on_drag_rest`]），接着往里拖。

use std::rc::Rc;
use std::time::{Duration, Instant};

use tondo::{DragOrigin, Transfer, TransferKinds};

use super::List;
use crate::widget::{Change, Event, EventCx, Status};

const FILES: TransferKinds = TransferKinds {
    text: false,
    files: true,
    image: false,
};

/// 拖着文件在能放进去的一项上停多久打开它。
const REST: Duration = Duration::from_millis(500);

type Takes<S> = Box<dyn Fn(&S, usize, DragOrigin) -> bool>;
type DropAction<S> = Rc<dyn Fn(&mut S, usize, Vec<String>, DragOrigin)>;
pub(super) type RestAction<S> = Rc<dyn Fn(&mut S, usize)>;

/// 拖着停在能放进去的哪一项上、从什么时候；停够了打开过一次就不再开。
pub(super) struct Resting {
    item: usize,
    since: Instant,
    opened: bool,
}

pub(super) struct DropInto<S> {
    takes: Takes<S>,
    on_drop: DropAction<S>,
}

impl<S: 'static> List<S> {
    /// 文件能放进哪几项（文件夹）：拖着文件停在 `takes` 说放得进的那一项上时它亮起来，放下了交给 `on_drop`
    /// （第几项、`file://` 地址、谁拖来的）。`takes` 也知道谁拖来的：自己拖出来的文件夹不能放进它自己。
    pub fn drop_into(
        mut self,
        takes: impl Fn(&S, usize, DragOrigin) -> bool + 'static,
        on_drop: impl Fn(&mut S, usize, Vec<String>, DragOrigin) + 'static,
    ) -> Self {
        self.drop_into = Some(Rc::new(DropInto {
            takes: Box::new(takes),
            on_drop: Rc::new(on_drop),
        }));
        self
    }

    /// 拖着文件在能放进去的一项上停了半秒做什么（文件夹打开，接着往里拖）。
    pub fn on_drag_rest(mut self, action: impl Fn(&mut S, usize) + 'static) -> Self {
        self.drop_rest = Some(Rc::new(action));
        self
    }

    /// 拖进来的事件：停在能放进去的一项上接住，放下交给应用。没给 [`Self::drop_into`] 的列表不接。
    pub(super) fn drop_event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        let Some(drop_into) = self.drop_into.clone() else {
            return Status::Ignored;
        };
        match event {
            Event::Wake => {
                self.open_rested(cx);
                Status::Ignored
            }
            &Event::DragOver {
                x,
                y,
                offered,
                origin,
            } if offered.files => {
                let target = self.drop_target(&drop_into, cx, (x, y), origin);
                self.rest_on(target, cx);
                self.drop_over(target);
                cx.invalidate(Change::ANIMATE);
                match target {
                    Some(_) => {
                        cx.accept_drop(FILES);
                        Status::Handled
                    }
                    None => Status::Ignored,
                }
            }
            Event::DragLeft => {
                self.rest_on(None, cx);
                self.drop_over(None);
                cx.invalidate(Change::ANIMATE);
                Status::Ignored
            }
            &Event::Drop {
                x,
                y,
                transfer: Transfer::Files(ref uris),
                origin,
            } => match self.drop_target(&drop_into, cx, (x, y), origin) {
                Some(item) => {
                    self.rest_on(None, cx);
                    self.drop_over(None);
                    cx.invalidate(Change::ANIMATE);
                    let (on_drop, uris) = (Rc::clone(&drop_into.on_drop), uris.clone());
                    cx.update(move |app| on_drop(app, item, uris, origin));
                    Status::Handled
                }
                None => Status::Ignored,
            },
            _ => Status::Ignored,
        }
    }

    /// 拖着停在了 `item` 上（`None` 是没停在能放的上面）：换了一项从头计时，半秒后醒来看还在不在。
    fn rest_on(&mut self, item: Option<usize>, cx: &mut EventCx<'_, S>) {
        if self.drop_rest.is_none() || self.resting.as_ref().map(|resting| resting.item) == item {
            return;
        }
        self.resting = item.map(|item| Resting {
            item,
            since: cx.now(),
            opened: false,
        });
        if item.is_some() {
            cx.wake_after(REST);
        }
    }

    /// 在同一项上停够了：打开它，这一趟不再开。
    fn open_rested(&mut self, cx: &mut EventCx<'_, S>) {
        let (Some(resting), Some(action)) = (&mut self.resting, self.drop_rest.clone()) else {
            return;
        };
        if resting.opened || cx.now().saturating_duration_since(resting.since) < REST {
            return;
        }
        resting.opened = true;
        let item = resting.item;
        cx.update(|app| action(app, item));
    }

    /// 窗口里 `(x, y)` 下面能放进去的那一项：整格都算，列头底下、只给人看的不算。
    fn drop_target(
        &self,
        drop_into: &DropInto<S>,
        cx: &EventCx<'_, S>,
        (x, y): (f64, f64),
        origin: DragOrigin,
    ) -> Option<usize> {
        if y < f64::from(cx.bounds().y + self.pinned) {
            return None;
        }
        self.item_under(self.to_content(cx, (x, y)))
            .filter(|&item| !self.is_inert(item) && (drop_into.takes)(cx.app(), item, origin))
    }
}
