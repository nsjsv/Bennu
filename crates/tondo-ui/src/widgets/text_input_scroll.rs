//! 多行框长到 [`MOST_ROWS`](super::shape) 行就不再长高，字在框里滚：滚轮、触控板、右边的滑块和别的滚动区一个手感，
//! 打字、贴、挪光标时跟着光标走。边框不跟着滚，下面的按钮也不被挤走。

use tondo::Rect;

use super::shape::PADDING;
use super::TextInput;
use crate::widget::{Animation, Change, Event, EventCx, Status};
use crate::widgets::scroll::WHEEL_STEP;
use crate::widgets::scroller::GUTTER;

impl<S: 'static> TextInput<S> {
    /// 字排好了、行数变了：最多滚多远跟着变。只有多行框的字会比框高。
    pub(super) fn fit_rows(&mut self) {
        let Some(shaped) = &self.shaped else {
            return;
        };
        let scale = shaped.scale;
        let logical = |physical: f32| f64::from(physical / scale);
        let (whole, shown) = (shaped.whole_height(self.lines), shaped.height(self.lines));
        self.scroller.arrange(logical(whole), logical(shown), scale);
    }

    /// 滑块在字右边的留白里；字都露着就没有这一条。
    pub(super) fn place_bar(&mut self, width: f32, height: f32) {
        let Some(shaped) = &self.shaped else {
            return;
        };
        let bar = match shaped.whole_height(self.lines) > shaped.height(self.lines) {
            true => (GUTTER * shaped.scale).round() as i32,
            false => 0,
        };
        let (right, bottom) = (width.round() as i32, height.round() as i32);
        self.scroller
            .set_gutter(Rect::from_edges(right - bar, 0, right, bottom));
    }

    pub(super) fn scroll_event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        let status = self.scroller.event(event, cx, WHEEL_STEP);
        if status == Status::Handled {
            cx.invalidate(Change::PAINT);
        }
        status
    }

    /// 打了字、挪了光标：框里滚到光标，外面的滚动区再把光标滚到看得见。
    pub(super) fn reveal_caret(&mut self, cx: &mut EventCx<'_, S>) {
        if let Some(shaped) = &self.shaped {
            let caret = shaped.text.caret(shaped.cursor);
            let (top, bottom) = (caret.top, caret.top + caret.height);
            let logical = |physical: f32| f64::from(physical / shaped.scale);
            // 连着上下的留白一起露：光标在头一行、末一行时滚到头。
            let margin = f64::from(2.0 * PADDING.1);
            self.scroller.reveal(logical(top), logical(bottom) + margin);
        }
        cx.reveal_caret();
    }

    /// 推一帧滚动，并进 `animation`。
    pub(super) fn step_scroll(&mut self, seconds: f64, animation: &mut Animation) {
        let scrolled = self.scroller.animate(seconds);
        animation.running |= scrolled.running;
        if scrolled.change != Change::NONE {
            // 框没变大小，不用重排：滑块换到新的地方，重画。
            self.fit_rows();
            animation.change |= Change::PAINT;
        }
    }

    /// 滚到了头，字比现在画着的再往上多少（物理像素）。
    pub(super) fn scroll_left(&self) -> i32 {
        let heading = self.scroller.heading() * f64::from(self.scroller.scale());
        heading.round() as i32 - self.scroller.pixel_offset() as i32
    }
}
