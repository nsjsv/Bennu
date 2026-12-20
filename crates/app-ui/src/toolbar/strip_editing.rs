//! 编辑状态下的一条栏：按指针算插入位置。

/// 视图告诉这条栏的编辑状态。
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct StripEditing {
    /// 从这条栏拖起来的那一项（布局里的下标）：它不再画，后面各项的插入位置要往前挪一格。
    pub(crate) lifted: Option<usize>,
}

impl StripEditing {
    fn position_without_lifted(&self, item: usize) -> usize {
        item - usize::from(self.lifted.is_some_and(|lifted| lifted < item))
    }

    /// 指针横坐标 `x` 对应的插入位置：插在中线在它右边的第一项前面；都在左边就放最后。
    /// `slots` 是这条栏里露着的项（布局下标、中线横坐标），按从左到右的顺序。位置按不画被拖起
    /// 那一项之后的序列算，和 `ToolbarLayout::insert` 一致。
    pub(crate) fn drop_index(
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

#[cfg(test)]
mod tests {
    use super::*;

    fn editing(lifted: Option<usize>) -> StripEditing {
        StripEditing { lifted }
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
}
