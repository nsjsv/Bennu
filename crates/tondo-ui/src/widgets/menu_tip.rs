//! 菜单里名字没写出来、写不下的横按钮，指着停一会儿在它下面浮出名字。画在菜单自己这块面里：菜单是单独弹出的面，窗口里的悬停
//! 提示（[`crate::tooltip`]）出不到它上面来。

use std::time::{Duration, Instant};

use tondo::{Painter, Rect};

use super::super::appear::{Appear, Appearance};
use super::super::tooltip::{paint_tip, tip_size, DELAY};
use super::{MenuPanel, RowText, PADDING};
use crate::widget::{Change, EventCx, PaintCx};

/// 离那一格多远（逻辑像素）。
const GAP: f32 = 4.0;

/// 浮出来的那一句。
pub(super) struct CellTip {
    /// 说的是哪一格（[`MenuPanel::part_of`] 的编号）；淡掉的时候还是它。
    part: usize,
    /// 指着它停到这时候就出来。
    due: Option<Instant>,
    appear: Appear,
    painted: Appearance,
}

impl CellTip {
    pub(super) fn new() -> Self {
        Self {
            part: 0,
            due: None,
            appear: Appear::hidden(),
            painted: Appearance::HIDDEN,
        }
    }

    pub(super) fn leave(&mut self) {
        self.due = None;
        self.appear.leave();
    }

    pub(super) fn due(&self) -> Option<Instant> {
        self.due
    }

    /// 到点了就出来。
    pub(super) fn wake(&mut self, now: Instant) {
        if self.due.is_some_and(|due| due <= now) {
            self.due = None;
            self.appear.come();
        }
    }

    pub(super) fn step(&mut self, seconds: f64) -> Change {
        self.appear.step(seconds);
        let look = self.appear.look();
        let change = Change::paint_if(&self.painted, &look);
        self.painted = look;
        change
    }

    pub(super) fn is_settled(&self) -> bool {
        self.appear.is_settled()
    }
}

impl<S: 'static> MenuPanel<S> {
    /// 高亮换了地方：原来那句收起，换到的那一格要是看不出叫什么，停一会儿再浮出来。开着子菜单时不出，会盖在它上面。
    pub(super) fn aim_tip(&mut self, cx: &mut EventCx<'_, S>) {
        self.tip.leave();
        let part = self.active.map(|row| self.part_of(row));
        let nameless = part.filter(|part| self.hides_name(*part, cx.scale()));
        if let (Some(part), None) = (nameless, self.open) {
            self.tip.part = part;
            self.tip.due = Some(cx.now() + DELAY);
            self.set_alarm(cx);
        }
    }

    /// 编号 `part` 是一格横按钮，它的名字没写出来，或者写不下。
    fn hides_name(&self, part: usize, scale: f32) -> bool {
        let (Some((row, cell)), Some((_, lines))) = (self.cell_of_part(part), &self.shaped) else {
            return false;
        };
        let item = &self.items[row];
        if item.buttons.is_empty() {
            return false;
        }
        let room = self.cell(row, cell, self.size.0, scale).width;
        !item.named || !Self::name_fits(&lines[row].cell_names[cell], room, scale)
    }

    /// 停一会儿才换的子菜单、才出来的名字都等着时，定时定在早的那个。
    pub(super) fn set_alarm(&self, cx: &mut EventCx<'_, S>) {
        let switching = self.pending.as_ref().map(|pending| pending.due);
        if let Some(due) = switching.into_iter().chain(self.tip.due()).min() {
            let left: Duration = due.duration_since(cx.now());
            cx.wake_after(left);
        }
    }

    /// 画浮出来的名字，`body` 是菜单在面上的范围。
    pub(super) fn paint_cell_tip(
        &self,
        painter: &mut Painter,
        cx: &mut PaintCx<'_>,
        lines: &[RowText],
        body: Rect,
    ) {
        // 菜单换了内容，那一格可能已经没有了。
        let cell = self.cell_of_part(self.tip.part);
        let (false, Some((row, cell))) = (self.tip.painted == Appearance::HIDDEN, cell) else {
            return;
        };
        let area = self.cell(row, cell, body.width, cx.scale);
        let area = area.translate(body.x, body.y);
        let name = &lines[row].cell_names[cell];
        let size = tip_size(name, cx.scale);
        let (width, height) = (size.width.round() as i32, size.height.round() as i32);
        let edge = cx.px(PADDING).round() as i32;
        // 靠边的那几格往里挪，不出菜单这块面。
        let middle = area.x + (area.width - width) / 2;
        let left = middle.min(body.right() - edge - width).max(body.x + edge);
        let top = area.bottom() + cx.px(GAP).round() as i32;
        let bounds = Rect::new(left, top, width, height);
        paint_tip(painter, cx, bounds, name, self.tip.painted);
    }
}
