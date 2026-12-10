//! 标签条滚到哪了，切到的标签在不在视野里。

use crate::view::{TAB_SPACING, TAB_STRIP_PADDING_X};

/// 标签条滚动区报上来的位置。只有标签放不下、能滚的时候才有。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TabStripScroll {
    pub(crate) offset_x: f32,
    pub(crate) viewport_width: f32,
    pub(crate) content_width: f32,
    /// 报的是几个标签时的排法：新开、关掉标签后，报上来之前存着的还是旧的，不能拿来算。
    pub(crate) tab_count: usize,
}

impl TabStripScroll {
    /// 第 `index` 个标签要露出来该滚到哪；已经整个看得见就不动。能滚的时候
    /// 标签都按同一宽度排，从内容宽度反推出来。露出来时边上留出标签条的内边距，不贴着边。
    pub(crate) fn offset_revealing(self, index: usize) -> Option<f32> {
        let count = self.tab_count.max(1);
        let gaps = TAB_SPACING * (count - 1) as f32;
        let slot = (self.content_width - 2.0 * TAB_STRIP_PADDING_X - gaps) / count as f32;
        let left = TAB_STRIP_PADDING_X + index as f32 * (slot + TAB_SPACING);
        let right = left + slot;
        if left - TAB_STRIP_PADDING_X < self.offset_x {
            Some(left - TAB_STRIP_PADDING_X)
        } else if right + TAB_STRIP_PADDING_X > self.offset_x + self.viewport_width {
            Some(right + TAB_STRIP_PADDING_X - self.viewport_width)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 10 个 140 宽的标签，视口 400 宽，滚到了 `offset_x`。
    fn ten_tabs_at(offset_x: f32) -> TabStripScroll {
        TabStripScroll {
            offset_x,
            viewport_width: 400.0,
            content_width: 10.0 * 140.0 + 9.0 * TAB_SPACING + 2.0 * TAB_STRIP_PADDING_X,
            tab_count: 10,
        }
    }

    #[test]
    fn a_tab_already_in_view_does_not_move_the_strip() {
        assert_eq!(ten_tabs_at(0.0).offset_revealing(1), None);
    }

    #[test]
    fn a_tab_past_the_right_edge_scrolls_until_it_shows_with_the_padding() {
        let right_of_fourth = TAB_STRIP_PADDING_X + 3.0 * (140.0 + TAB_SPACING) + 140.0;

        assert_eq!(
            ten_tabs_at(0.0).offset_revealing(3),
            Some(right_of_fourth + TAB_STRIP_PADDING_X - 400.0)
        );
    }

    #[test]
    fn a_tab_past_the_left_edge_scrolls_back_to_its_left_side() {
        let left_of_third = 2.0 * (140.0 + TAB_SPACING);

        assert_eq!(ten_tabs_at(900.0).offset_revealing(2), Some(left_of_third));
    }
}
