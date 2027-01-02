//! 文件能放进某几项的列表（文件夹那几行、那几格）：拖着文件停在能放进去的一项上，悬停那块换成强调色的样子
//! 滑过去；放下了交给应用。停在别的项、空白、列头上不接，交给外面（放进列表列的那个文件夹）；停在放不进的文件夹上
//! （原来就在那里的）谁也不接，不落到外面去。在一项上停半秒那一项打开（[`List::on_drag_rest`]），接着往里拖；拖到
//! 上下边上自己滚，够得着滚在外面的文件夹。

use std::rc::Rc;
use std::time::{Duration, Instant};

use tondo::{DragOrigin, Dropped, TransferKinds};

use super::List;
use crate::widget::{Change, Event, EventCx, Status};

/// 拖着文件在能放进去的一项上停多久打开它。
const REST: Duration = Duration::from_millis(500);

type Takes<S> = Box<dyn Fn(&S, usize, DragOrigin) -> Option<TransferKinds>>;
type DropAction<S> = Rc<dyn Fn(&mut S, usize, Dropped, DragOrigin)>;
pub(super) type RestAction<S> = Rc<dyn Fn(&mut S, usize)>;
pub(super) type LandingItem<S> = Rc<dyn Fn(&S, usize) -> usize>;

/// 拖着停在能放进去的哪一项上、从什么时候；停够了打开过一次就不再开。
pub(super) struct Resting {
    item: usize,
    since: Instant,
    opened: bool,
}

impl Resting {
    /// 条目换了格（[`List::reweave`]）。
    pub(super) fn renumber(&mut self, moved: impl Fn(usize) -> usize) {
        self.item = moved(self.item);
    }
}

pub(super) struct DropInto<S> {
    takes: Takes<S>,
    on_drop: DropAction<S>,
}

/// 拖着停在列表的哪儿。
enum Landing {
    /// 列表里不管放东西的地方：外面的接。
    Outside,
    /// 一个放不进的文件夹上：谁也不接，放下了哪也不去。
    Refused,
    /// 第几格，它收哪几种。
    On(usize, TransferKinds),
}

impl<S: 'static> List<S> {
    /// 东西能放进哪几项（文件夹）：`takes` 说这一项收哪几种，拖着的里面有要的，停在上面它就亮起来，放下了交给
    /// `on_drop`（第几项、内容或者没收成的原因、谁拖来的）。不是放东西的地方（文件）答 `None`，外面的接；是、可是
    /// 放不进（自己拖出来的文件夹放进它自己）答 [`TransferKinds::NONE`]，谁也不接。
    pub fn drop_into(
        mut self,
        takes: impl Fn(&S, usize, DragOrigin) -> Option<TransferKinds> + 'static,
        on_drop: impl Fn(&mut S, usize, Dropped, DragOrigin) + 'static,
    ) -> Self {
        self.drop_into = Some(Rc::new(DropInto {
            takes: Box::new(takes),
            on_drop: Rc::new(on_drop),
        }));
        self
    }

    /// 停在一项上算停在哪一项上（展开的文件夹里的文件算它所在的文件夹）：亮的、问的、放进去的都是那一项。
    /// 每挪一下问一次，要快。不给就是它自己。
    pub fn drop_counts_as(mut self, landing: impl Fn(&S, usize) -> usize + 'static) -> Self {
        self.drop_landing = Some(Rc::new(landing));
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
                self.scroll_at_edge(cx);
                self.wake_for_drag(cx);
                Status::Ignored
            }
            &Event::DragOver {
                x,
                y,
                offered,
                origin,
            } => {
                if self.drag_scrolled_at.is_none() && self.drag_scroll_speed(cx, (x, y)) != 0.0 {
                    self.drag_scrolled_at = Some(cx.now());
                }
                let landing = self.drop_target(&drop_into, cx, (x, y), offered, origin);
                let target = match landing {
                    Landing::On(slot, _) => Some(slot),
                    Landing::Outside | Landing::Refused => None,
                };
                self.rest_on(target, cx);
                self.wake_for_drag(cx);
                // 停在原地又问了一遍，是内容在底下挪了（排完版框架重问）：亮的那块直接到位，滑过去会一路落在后面。
                match self.drag_point.replace((x, y)) == Some((x, y)) {
                    true => self.drop_lands_on(target),
                    false => self.drop_over(target),
                }
                cx.invalidate(Change::ANIMATE);
                match landing {
                    Landing::On(_, takes) => {
                        cx.accept_drop(takes);
                        Status::Handled
                    }
                    Landing::Refused => Status::Handled,
                    Landing::Outside => Status::Ignored,
                }
            }
            Event::DragLeft => {
                self.leave_drag(cx);
                Status::Ignored
            }
            &Event::Drop {
                x,
                y,
                ref transfer,
                origin,
            } => {
                let landing =
                    self.drop_target(&drop_into, cx, (x, y), TransferKinds::ANYTHING, origin);
                self.leave_drag(cx);
                match landing {
                    Landing::On(slot, _) => {
                        let item = self.item(slot);
                        let (on_drop, dropped) = (Rc::clone(&drop_into.on_drop), transfer.clone());
                        cx.update(move |app| on_drop(app, item, dropped, origin));
                        Status::Handled
                    }
                    Landing::Refused => Status::Handled,
                    Landing::Outside => Status::Ignored,
                }
            }
            _ => Status::Ignored,
        }
    }

    /// 拖着的文件不归这个列表接了（挪到了别处、拖出窗口、放下了）：亮着的那块淡出，不再计时。还在边上滚着的
    /// 不在这里停：拖着的可能还在列表上（停在了文件那一行），醒来时看它还在不在。
    fn leave_drag(&mut self, cx: &mut EventCx<'_, S>) {
        self.rest_on(None, cx);
        self.drop_over(None);
        cx.invalidate(Change::ANIMATE);
    }

    /// 拖着停在了 `item` 上（`None` 是没停在能放的上面）：换了一项从头计时。
    fn rest_on(&mut self, item: Option<usize>, cx: &EventCx<'_, S>) {
        if self.drop_rest.is_none() || self.resting.as_ref().map(|resting| resting.item) == item {
            return;
        }
        self.resting = item.map(|item| Resting {
            item,
            since: cx.now(),
            opened: false,
        });
    }

    /// 定下次醒来：在边上滚着每帧醒（顺便看停够了没有），不然停着的那一项满半秒时醒。每个控件只有一个定时，
    /// 两件事得在一处合着定，分开定后定的会把先定的冲掉。
    fn wake_for_drag(&self, cx: &mut EventCx<'_, S>) {
        if self.drag_scrolled_at.is_some() {
            cx.wake_after(Duration::ZERO);
        } else if let Some(Resting {
            since,
            opened: false,
            ..
        }) = self.resting
        {
            cx.wake_after(since + REST - cx.now());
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
        let item = self.weave.item(resting.item);
        cx.update(|app| action(app, item));
    }

    /// 在边上自己滚的一帧：拖着的还停在这个列表的边上，就按离上一帧过去的时间滚一段（排完版框架按停着的地方
    /// 重新问底下谁接，亮的那一项跟着换）；拖走了、放下了、离开了边就停。
    fn scroll_at_edge(&mut self, cx: &mut EventCx<'_, S>) {
        let Some(last) = self.drag_scrolled_at else {
            return;
        };
        let bounds = cx.bounds();
        let speed = cx
            .drag_at()
            .filter(|&(x, y)| bounds.contains(x, y))
            .map_or(0.0, |at| self.drag_scroll_speed(cx, at));
        if speed == 0.0 {
            self.drag_scrolled_at = None;
            return;
        }
        let now = cx.now();
        self.scroller
            .shift(speed * now.saturating_duration_since(last).as_secs_f64());
        self.drag_scrolled_at = Some(now);
        cx.invalidate(Change::LAYOUT);
    }

    /// 拖着停在 `at` 时每秒滚多少逻辑像素：停在边上、那边还有没露出来的才滚。
    fn drag_scroll_speed(&self, cx: &EventCx<'_, S>, at: (f64, f64)) -> f64 {
        let speed = self.scroll_speed(cx, at);
        match self.scroller.has_room(speed) {
            true => speed,
            false => 0.0,
        }
    }

    /// 窗口里 `at` 是放到哪：整格都算，列头底下、只给人看的不算。停在展开的文件夹里面（里面的一项上、那层底上）的
    /// 问那个文件夹，它不接也不轮到外面：在它里面松手，不会落到它外面去。
    fn drop_target(
        &self,
        drop_into: &DropInto<S>,
        cx: &EventCx<'_, S>,
        at: (f64, f64),
        offered: TransferKinds,
        origin: DragOrigin,
    ) -> Landing {
        if self.above_items(cx, at) {
            return Landing::Outside;
        }
        let at = self.to_content(cx, at);
        let (slot, inside) = match self.item_under(at).filter(|&slot| !self.is_inert(slot)) {
            Some(under) => {
                let slot = match &self.drop_landing {
                    Some(landing) => self.weave.slot(landing(cx.app(), self.item(under))),
                    None => under,
                };
                (slot, slot != under)
            }
            None => match self.lines.band_at(at.1 / f64::from(cx.scale())) {
                Some(band) => (band.strand.folder, true),
                None => return Landing::Outside,
            },
        };
        match (drop_into.takes)(cx.app(), self.item(slot), origin) {
            Some(takes) if takes.any_of(offered) => Landing::On(slot, takes),
            None if !inside => Landing::Outside,
            Some(_) | None => Landing::Refused,
        }
    }
}
