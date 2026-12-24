//! 看得见的条目报给应用（[`List::on_shown`]）：应用只为这几项读缩略图、补文件信息。滚着的时候说一声在滚：一闪而过的
//! 应用先不解图，停稳了再报一次，从停下的地方做起。停着时换了位置的（进出文件夹、换显示方式）不算滚。

use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use super::List;
use crate::widget::{Animation, EventCx};

pub(super) type ShownAction<S> = Rc<dyn Fn(&mut S, &[Range<usize>], ScrollMotion)>;

/// 这么久（秒）没再挪就算停下：比触控板慢慢滑时两次之间长。
const SETTLE: f64 = 0.15;

/// 报的时候列表在滚还是停着。报过在滚的，停稳了一定再报一次。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScrollMotion {
    Moving,
    #[default]
    Resting,
}

/// 报到哪了。
#[derive(Default)]
pub(super) struct Report {
    /// 上次报的。排版时生成的换了先记着（排版时改不了应用状态），下一个 [`crate::widget::Event::Wake`] 交。
    items: Range<usize>,
    motion: ScrollMotion,
    /// 现在滚着没有，不动了多久（秒）。
    now: ScrollMotion,
    still: f64,
}

impl Report {
    fn is_due(&self, items: &Range<usize>) -> bool {
        self.items != *items
            || (self.motion, self.now) == (ScrollMotion::Moving, ScrollMotion::Resting)
    }
}

impl<S: 'static> List<S> {
    /// 生成的条目换了时做什么（看得见的那些，加上下多生成的几行；滚动、换大小、条目变了都算）：应用照它
    /// 只为这几行读缩略图、补文件信息。
    pub fn on_shown(self, action: impl Fn(&mut S, Range<usize>, ScrollMotion) + 'static) -> Self {
        self.on_shown_runs(move |app, runs, motion| {
            let [shown] = runs else {
                panic!("有就地展开的网格看得见的不连着：用 on_shown_runs");
            };
            action(app, shown.clone(), motion);
        })
    }

    /// 同 [`List::on_shown`]，给有就地展开的文件夹（[`List::unfolded`]）的网格：看得见的是好几段。
    pub fn on_shown_runs(
        mut self,
        action: impl Fn(&mut S, &[Range<usize>], ScrollMotion) + 'static,
    ) -> Self {
        self.on_shown = Some(Rc::new(action));
        self
    }

    /// 醒来了：有没报的就报。
    pub(super) fn report_shown(&mut self, cx: &mut EventCx<'_, S>) {
        let Some(action) = self.on_shown.clone() else {
            return;
        };
        if self.report.is_due(&self.items) {
            self.report.items = self.items.clone();
            self.report.motion = self.report.now;
            let items = self.weave.items(&self.items);
            let motion = self.report.now;
            cx.update(|app| action(app, &items, motion));
        }
    }

    /// 推一帧：滚动区挪了就是在滚，停稳以前接着推。
    pub(super) fn step_report(&mut self, seconds: f64) -> Animation {
        if self.on_shown.is_none() {
            return Animation::IDLE;
        }
        let report = &mut self.report;
        if self.scroller.take_moved() {
            (report.now, report.still) = (ScrollMotion::Moving, 0.0);
        } else if report.now == ScrollMotion::Moving {
            report.still += seconds;
            if report.still >= SETTLE {
                report.now = ScrollMotion::Resting;
            }
        }
        Animation {
            running: report.now == ScrollMotion::Moving,
            wake: report.is_due(&self.items).then_some(Duration::ZERO),
            ..Animation::IDLE
        }
    }
}
