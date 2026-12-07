//! 编辑状态下的一条栏：按指针算插入位置、各项滑开让位、描框。

use std::time::{Duration, Instant};

use iced::{Background, Border, Color, Theme};

use bennu_theme::animation::{ease_out_cubic, elapsed_fraction_at};
use bennu_theme::metrics::CONTROL_RADIUS;
use bennu_theme::ui_colors;

use super::ToolbarRow;

/// 各项挪到新位置的时长。
const SLIDE_DURATION: Duration = Duration::from_millis(160);
/// 指针在栏的上下边外多远还算在这条栏上：栏不高，拖着找准它不容易。
pub(super) const DROP_REACH: f32 = 8.0;

/// 视图告诉这条栏的编辑状态。
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct StripEditing {
    /// 有项已经拖起来了：这条栏按指针报插入位置。
    pub(crate) dragging: bool,
    /// 从这条栏拖起来的那一项（布局里的下标）：它不再画，后面各项的插入位置要往前挪一格。
    pub(crate) lifted: Option<usize>,
    /// 这一条画成几行时是第几行；插入位置按行报，各行互不覆盖。
    pub(crate) strip: u8,
    /// 放进这一行的项进布局的哪一行。
    pub(crate) row: ToolbarRow,
    /// 布局改过几次（`ToolbarEditing::revision`）：变了就不滑，各项直接到位。
    pub(crate) revision: u64,
}

impl StripEditing {
    fn position_without_lifted(&self, item: usize) -> usize {
        item - usize::from(self.lifted.is_some_and(|lifted| lifted < item))
    }

    /// 指针横坐标 `x` 对应的插入位置：插在中线在它右边的第一项前面；都在左边就放最后。
    /// `slots` 是这条栏里露着的项（布局下标、中线横坐标），按从左到右的顺序。位置按不画被拖起
    /// 那一项之后的序列算，和 `ToolbarLayout::insert` 一致。
    pub(super) fn drop_index(
        &self,
        slots: impl IntoIterator<Item = (usize, f32)>,
        x: f32,
    ) -> usize {
        let mut last = None;
        for (item, center) in slots {
            if center > x {
                return self.position_without_lifted(item);
            }
            last = Some(item);
        }
        last.map_or(0, |item| self.position_without_lifted(item) + 1)
    }
}

/// 各项从上一次画的位置滑到新位置。按布局下标认项：拖起、放下时下标没变的项就是同一项。
#[derive(Debug, Default)]
pub(super) struct Slides {
    entries: Vec<Slide>,
}

#[derive(Debug, Clone, Copy)]
struct Slide {
    item: usize,
    x: f32,
    /// 开始滑时离新位置还差多少（画的时候按时间缩到 0）。
    from: f32,
    started: Instant,
}

impl Slide {
    fn offset(&self, now: Instant) -> f32 {
        let progress = elapsed_fraction_at(self.started, now, SLIDE_DURATION);
        self.from * (1.0 - ease_out_cubic(progress))
    }
}

impl Slides {
    /// 排好一次：位置变了的项从它此刻画在的地方开始滑。
    pub(super) fn settle(&mut self, placed: impl IntoIterator<Item = (usize, f32)>, now: Instant) {
        let previous = std::mem::take(&mut self.entries);
        self.entries = placed
            .into_iter()
            .map(
                |(item, x)| match previous.iter().find(|slide| slide.item == item) {
                    Some(slide) => {
                        let shown = slide.x + slide.offset(now);
                        if (shown - x).abs() < 0.5 {
                            Slide { x, ..*slide }
                        } else {
                            Slide {
                                item,
                                x,
                                from: shown - x,
                                started: now,
                            }
                        }
                    }
                    None => Slide {
                        item,
                        x,
                        from: 0.0,
                        started: now,
                    },
                },
            )
            .collect();
    }

    pub(super) fn forget(&mut self) {
        self.entries.clear();
    }

    pub(super) fn offset(&self, item: usize, now: Instant) -> f32 {
        self.entries
            .iter()
            .find(|slide| slide.item == item)
            .map_or(0.0, |slide| slide.offset(now))
    }

    pub(super) fn moving(&self, now: Instant) -> bool {
        self.entries
            .iter()
            .any(|slide| slide.offset(now).abs() >= 0.5)
    }
}

/// 编辑时栏的项区域：淡淡铺一层强调色，描一圈强调色细边，一眼看出「这条现在能摆」。
pub(super) fn editing_frame(theme: &Theme) -> (Background, Border) {
    let primary = ui_colors(theme).primary;
    (
        Background::Color(Color { a: 0.06, ..primary }),
        Border {
            color: Color { a: 0.45, ..primary },
            width: 1.5,
            radius: CONTROL_RADIUS.into(),
        },
    )
}

/// 编辑时指针下那一项四周的淡底。
pub(super) fn hovered_item_tint(theme: &Theme) -> Background {
    Background::Color(Color {
        a: 0.07,
        ..ui_colors(theme).on_surface
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editing(lifted: Option<usize>) -> StripEditing {
        StripEditing {
            dragging: true,
            lifted,
            strip: 0,
            row: ToolbarRow::First,
            revision: 0,
        }
    }

    #[test]
    fn toolbar_drop_target_follows_the_midlines() {
        let slots = [(0, 20.0), (1, 60.0), (2, 100.0)];
        let strip = editing(None);
        assert_eq!(strip.drop_index(slots, 5.0), 0);
        assert_eq!(strip.drop_index(slots, 30.0), 1);
        assert_eq!(strip.drop_index(slots, 99.0), 2);
        assert_eq!(strip.drop_index(slots, 140.0), 3);
        assert_eq!(strip.drop_index([], 140.0), 0);
    }

    #[test]
    fn toolbar_drop_target_skips_the_lifted_item() {
        // 第 1 项被拖起来了，栏里只画 0、2、3。
        let slots = [(0, 20.0), (2, 60.0), (3, 100.0)];
        let strip = editing(Some(1));
        assert_eq!(strip.drop_index(slots, 30.0), 1);
        assert_eq!(strip.drop_index(slots, 70.0), 2);
        assert_eq!(strip.drop_index(slots, 140.0), 3);
    }

    #[test]
    fn toolbar_slides_start_from_where_the_item_was_drawn() {
        let start = Instant::now();
        let mut slides = Slides::default();
        slides.settle([(0, 0.0), (1, 40.0)], start);
        assert_eq!(slides.offset(1, start), 0.0);
        // 前面让出一个空位，第 1 项往右挪 34：先画在原地，再滑过去。
        slides.settle([(0, 0.0), (1, 74.0)], start);
        assert_eq!(slides.offset(1, start), -34.0);
        assert!(slides.moving(start));
        let later = start + SLIDE_DURATION;
        assert_eq!(slides.offset(1, later), 0.0);
        assert!(!slides.moving(later));
    }
}
