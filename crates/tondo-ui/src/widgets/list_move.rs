//! 拖着换顺序的列表（批量改名的预览）：按住一行拖开，两行中间亮一道线标出松手会落在哪，拖到上下边上自己滚；
//! 松手报从第几个挪到了第几个（和 [`crate::reorder`] 一样，`to` 是挪好以后的序号）。几万行也只生成看得见的。
//! 行里自己接按下的（输入框、按钮）照常点，从那里拖不起来。

use std::rc::Rc;
use std::time::{Duration, Instant};

use tondo::{Painter, PointerButton, Rect};

use super::select::DRAG_THRESHOLD;
use super::List;
use crate::widget::{Change, Event, EventCx, PaintCx, Status, Widget};

/// 那道线多粗（逻辑像素）。
const LINE: f32 = 2.0;

pub(super) type MoveAction<S> = Rc<dyn Fn(&mut S, usize, usize)>;

/// 按住的那一行。
pub(super) struct Moving {
    from: usize,
    /// 按下的地方、指针现在在哪（窗口坐标，物理像素）。
    at: (f64, f64),
    pointer: (f64, f64),
    /// 挪开过手抖的距离，在拖了。
    dragging: bool,
    /// 松手会落在第几行的上边（`count` 是最后一行的下边）；落回原处是 `None`。
    gap: Option<usize>,
    /// 上次自动滚的时刻；没在滚是 `None`。
    scrolled_at: Option<Instant>,
}

impl<S: 'static> List<S> {
    /// 能按住一行拖着换顺序：松手时第 `from` 个挪到了第 `to` 个位置。只给不分组的列表用；能挪的列表不能选
    /// （按下是拖，不是选）。
    pub fn on_move(mut self, action: impl Fn(&mut S, usize, usize) + 'static) -> Self {
        self.on_move = Some(Rc::new(action));
        self
    }

    pub(super) fn move_event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        match (event, self.moving.take()) {
            (
                &Event::PointerPressed {
                    x,
                    y,
                    button: PointerButton::Primary,
                },
                _,
            ) => match self.hit(cx, x, y) {
                Some(from) => {
                    cx.capture_pointer();
                    self.moving = Some(Moving {
                        from,
                        at: (x, y),
                        pointer: (x, y),
                        dragging: false,
                        gap: None,
                        scrolled_at: None,
                    });
                    Status::Handled
                }
                None => Status::Ignored,
            },
            (&Event::PointerMoved { x, y }, Some(mut moving)) => {
                let reach = DRAG_THRESHOLD * f64::from(cx.scale());
                moving.dragging |=
                    (x - moving.at.0).abs() > reach || (y - moving.at.1).abs() > reach;
                moving.pointer = (x, y);
                if moving.dragging
                    && moving.scrolled_at.is_none()
                    && self.scroll_speed(cx, (x, y)) != 0.0
                {
                    moving.scrolled_at = Some(cx.now());
                    cx.wake_after(Duration::ZERO);
                }
                self.aim(&mut moving, cx);
                self.moving = Some(moving);
                Status::Handled
            }
            // 自动滚的一帧：按过去的时间滚一段，线跟着指针下面换了的行走。
            (Event::Wake, Some(mut moving)) => {
                if let Some(last) = moving.scrolled_at {
                    let speed = self.scroll_speed(cx, moving.pointer);
                    moving.scrolled_at = (speed != 0.0).then(|| cx.now());
                    if speed != 0.0 {
                        let seconds = cx.now().saturating_duration_since(last).as_secs_f64();
                        self.scroller.shift(speed * seconds);
                        cx.invalidate(Change::LAYOUT);
                        cx.wake_after(Duration::ZERO);
                        self.aim(&mut moving, cx);
                    }
                }
                self.moving = Some(moving);
                Status::Ignored
            }
            (
                &Event::PointerReleased {
                    button: PointerButton::Primary,
                    ..
                },
                Some(moving),
            ) => {
                if let Some(gap) = moving.gap {
                    let to = if gap > moving.from { gap - 1 } else { gap };
                    let action = self.on_move.clone().expect("能挪的列表才走到这里");
                    cx.update(|app| action(app, moving.from, to));
                    cx.invalidate(Change::PAINT);
                }
                Status::Handled
            }
            (_, moving) => {
                self.moving = moving;
                Status::Ignored
            }
        }
    }

    /// 指针现在在哪两行中间；换了就重画那道线。离按住那行的上下边最近时是落回原处，不画。
    fn aim(&self, moving: &mut Moving, cx: &mut EventCx<'_, S>) {
        let row = f64::from(self.row_height * cx.scale());
        let (_, y) = self.to_content(cx, moving.pointer);
        // 指针在第一行上面时是负的，换成整数就是 0。
        let gap = ((y / row).round() as usize).min(self.count);
        let gap = (moving.dragging && gap != moving.from && gap != moving.from + 1).then_some(gap);
        if gap != moving.gap {
            moving.gap = gap;
            cx.invalidate(Change::PAINT);
        }
    }

    /// 松手会落在哪：那两行中间一道强调色的线，两头缩进和格子里的字对齐。画在各行底下：行里不垫底色，看得见。
    pub(super) fn paint_gap(&self, painter: &mut Painter, cx: &PaintCx<'_>) {
        let Some(gap) = self.moving.as_ref().and_then(|moving| moving.gap) else {
            return;
        };
        let area = self.scroll_area(cx.bounds);
        let thickness = cx.px(LINE).round();
        let inset = cx.px(super::columns::CELL_PADDING).round() as i32;
        let y = area.y as f32 + gap as f32 * cx.px(self.row_height)
            - self.scroller.pixel_offset() as f32
            - thickness / 2.0;
        let line = Rect::new(
            area.x + inset,
            y.round() as i32,
            area.width - 2 * inset,
            thickness as i32,
        );
        painter.fill_rounded_rect(line, thickness / 2.0, cx.theme.palette.accent);
    }
}
