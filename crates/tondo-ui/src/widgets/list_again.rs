//! 再点一下：本来就只选中这一个，又点在它的字上（[`crate::InPlace`]），松开以后过了双击的间隔没做别的才算（点两次改名）。
//! 接着按下（双击）、拖走、按键、滚动、选中换了、焦点走了都不算；窗口、列表本来没拿着焦点的那一下也不算，那是切过来。

use std::time::Instant;

use tondo::PointerButton;

use super::List;
use crate::widget::{Event, EventCx, PressAgain};

/// 这一下算到哪了。
pub(super) enum Again<S> {
    /// 没有。
    Idle,
    /// 按着，松开时没拖走就接着等。
    Pressed(PressAgain<S>),
    /// 松开了，到 `at` 还没做别的就做。
    Due { action: PressAgain<S>, at: Instant },
}

impl<S: 'static> List<S> {
    /// 按在第 `index` 个上（没按 Ctrl、Shift，不是双击的第二下）：是不是「再点一下」，在换选中之前问。
    pub(super) fn pressed_again(
        &self,
        index: usize,
        (x, y): (f64, f64),
        cx: &EventCx<'_, S>,
    ) -> Again<S> {
        let alone = self.selection.len() == 1 && self.selection.contains(index);
        if !(alone && self.has_focus && cx.window_state().active) {
            return Again::Idle;
        }
        let cell = self.cell_node(cx, index).expect("按得到的条目生成了");
        cx.tree
            .hit_within(cell, x, y)
            .into_iter()
            .find_map(|node| cx.tree.widget(node).pressed_again())
            .map_or(Again::Idle, Again::Pressed)
    }

    /// 每个事件都先过这里：松开了开始等，到时间了就做，做了别的就算了。
    pub(super) fn again_event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) {
        let again = std::mem::replace(&mut self.again, Again::Idle);
        self.again = match (again, event) {
            (Again::Idle, _) => Again::Idle,
            (
                Again::Pressed(action),
                Event::PointerReleased {
                    button: PointerButton::Primary,
                    ..
                },
            ) => {
                cx.wake_after(cx.double_click());
                Again::Due {
                    action,
                    at: cx.now() + cx.double_click(),
                }
            }
            (Again::Due { action, at }, Event::Wake) => match at.checked_duration_since(cx.now()) {
                Some(left) if !left.is_zero() => {
                    cx.wake_after(left);
                    Again::Due { action, at }
                }
                _ => {
                    cx.update(|app| action(app));
                    Again::Idle
                }
            },
            // 指针挪一挪不算做了别的：拖走时那一下在 [`List::pointer_moved`] 里作废。
            (again, Event::PointerMoved { .. } | Event::Hovered(_) | Event::HoverSpent) => again,
            (again @ Again::Pressed(_), Event::Wake) => again,
            (Again::Pressed(_) | Again::Due { .. }, _) => Again::Idle,
        };
    }
}
