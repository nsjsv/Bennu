//! Compute the damage between frames.
use crate::core::Rectangle;

/// Diffs the damage regions given some previous and current primitives.
pub fn diff<T>(
    previous: &[T],
    current: &[T],
    bounds: impl Fn(&T) -> Vec<Rectangle>,
    diff: impl Fn(&T, &T) -> Vec<Rectangle>,
) -> Vec<Rectangle> {
    let damage = previous.iter().zip(current).flat_map(|(a, b)| diff(a, b));

    if previous.len() == current.len() {
        damage.collect()
    } else {
        let (smaller, bigger) = if previous.len() < current.len() {
            (previous, current)
        } else {
            (current, previous)
        };

        // Extend damage by the added/removed primitives
        damage
            .chain(bigger[smaller.len()..].iter().flat_map(bounds))
            .collect()
    }
}

/// Computes the damage regions given some previous and current primitives.
pub fn list<T>(
    previous: &[T],
    current: &[T],
    bounds: impl Fn(&T) -> Vec<Rectangle>,
    are_equal: impl Fn(&T, &T) -> bool,
) -> Vec<Rectangle> {
    diff(previous, current, &bounds, |a, b| {
        if are_equal(a, b) {
            vec![]
        } else {
            bounds(a).into_iter().chain(bounds(b)).collect()
        }
    })
}

/// Groups the given damage regions that are close together inside the given
/// bounds.
///
/// Bennu 补丁：每块区域都要把所有层重走一遍（设裁剪遮罩、重填跨过它的矩形），
/// 一块区域的固定开销远大于它多出来的像素。上游只按「离原点的距离」排序后
/// 与前一块贪心合并：两列一起变（列表的图标和行尾箭头）在这个顺序里交错，
/// 永远合不上，滚动一帧碎成一百多块。现在一块区域能和任何一组合并就并进去；
/// 剩下的组还多，就每次并掉「并起来多出面积最少」的两组，直到不超过几块。
/// 不能一下子并成外框：滚动时露出的一条在底部、指针下换了的两行在中间、滚动条和
/// 状态栏在边上，外框就是整个列表，挪像素白做（2026-12-09，重画面积是要的 4 倍多）。
pub fn group(damage: Vec<Rectangle>, bounds: Rectangle) -> Vec<Rectangle> {
    const AREA_THRESHOLD: f32 = 20_000.0;
    const MAX_GROUPS: usize = 4;

    let mut groups: Vec<Rectangle> = Vec::new();

    for region in damage
        .into_iter()
        .filter_map(|region| region.intersection(&bounds))
        .filter(|region| region.width >= 1.0 && region.height >= 1.0)
    {
        let mut merged = region;

        // 并完的组可能又能和别的组合并，一直吸收到没有划算的为止。
        while let Some(index) = groups
            .iter()
            .position(|group| merge_cost(&merged, group) <= AREA_THRESHOLD)
        {
            merged = merged.union(&groups.swap_remove(index));
        }

        groups.push(merged);
    }

    merge_cheapest_pairs(groups, MAX_GROUPS)
}

/// 两块并成外框比各自多出来的面积。
fn merge_cost(a: &Rectangle, b: &Rectangle) -> f32 {
    a.union(b).area() - a.area() - b.area()
}

/// 每次并掉代价最小的两组，直到剩 `limit` 组。代价放在最小堆里，并完只补新组和其余各组的
/// 代价：零散的变化多时组也多，每次都重算全部两两代价是 O(n³)，一帧就耗进去了。
fn merge_cheapest_pairs(groups: Vec<Rectangle>, limit: usize) -> Vec<Rectangle> {
    use std::cmp::{Ordering, Reverse};
    use std::collections::BinaryHeap;

    struct Pair {
        cost: f32,
        a: usize,
        b: usize,
    }

    impl PartialEq for Pair {
        fn eq(&self, other: &Self) -> bool {
            self.cmp(other) == Ordering::Equal
        }
    }

    impl Eq for Pair {}

    impl PartialOrd for Pair {
        fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
            Some(self.cmp(other))
        }
    }

    impl Ord for Pair {
        fn cmp(&self, other: &Self) -> Ordering {
            self.cost.total_cmp(&other.cost)
        }
    }

    if groups.len() <= limit {
        return groups;
    }

    // 并掉的组留个空位（None），堆里提到它的旧代价取出来时跳过。
    let mut slots: Vec<Option<Rectangle>> = groups.into_iter().map(Some).collect();
    let mut alive = slots.len();
    let mut pairs = BinaryHeap::new();
    for a in 0..slots.len() {
        for b in a + 1..slots.len() {
            if let (Some(first), Some(second)) = (&slots[a], &slots[b]) {
                pairs.push(Reverse(Pair {
                    cost: merge_cost(first, second),
                    a,
                    b,
                }));
            }
        }
    }

    while alive > limit {
        let Some(Reverse(Pair { a, b, .. })) = pairs.pop() else {
            break;
        };
        let (Some(first), Some(second)) = (slots[a], slots[b]) else {
            continue;
        };
        slots[a] = None;
        slots[b] = None;
        let merged = first.union(&second);
        let index = slots.len();
        for (other, group) in slots.iter().enumerate() {
            if let Some(group) = group {
                pairs.push(Reverse(Pair {
                    cost: merge_cost(&merged, group),
                    a: other,
                    b: index,
                }));
            }
        }
        slots.push(Some(merged));
        alive -= 1;
    }

    slots.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, width: f32, height: f32) -> Rectangle {
        Rectangle {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn two_columns_changing_together_stay_a_handful_of_regions() {
        let bounds = rect(0.0, 0.0, 1600.0, 1200.0);
        // 多栏视图滚动一帧：每行一个图标、一个行尾箭头。
        let damage = (0..40)
            .flat_map(|row| {
                let y = 40.0 + row as f32 * 26.0;
                [rect(236.0, y, 22.0, 22.0), rect(539.0, y, 16.0, 16.0)]
            })
            .collect();

        let groups = group(damage, bounds);

        assert!(groups.len() <= 4, "{groups:?}");
        for row in 0..40 {
            let y = 40.0 + row as f32 * 26.0;
            for changed in [rect(236.0, y, 22.0, 22.0), rect(539.0, y, 16.0, 16.0)] {
                assert!(groups.iter().any(|group| changed.is_within(group)));
            }
        }
    }

    /// 滚动一帧：底部露出一条、中间指针下换了两行、顶部有被裁掉的几小条、右边滚动条、
    /// 底下状态栏的一段字。并成几组以后，重画面积要和这几处加起来差不多，不能是整个列表。
    #[test]
    fn scattered_changes_merge_into_a_few_tight_groups_not_one_outer_box() {
        let bounds = rect(0.0, 0.0, 1920.0, 1080.0);
        let changes = vec![
            rect(186.0, 931.0, 1726.0, 89.0),
            rect(186.0, 421.0, 1726.0, 30.0),
            rect(186.0, 505.0, 1726.0, 30.0),
            rect(246.0, 48.0, 96.0, 4.0),
            rect(994.0, 48.0, 123.0, 4.0),
            rect(1660.0, 48.0, 21.0, 4.0),
            rect(1905.0, 48.0, 5.0, 30.0),
            rect(192.0, 1031.0, 42.0, 16.0),
        ];
        let changed_area: f32 = changes.iter().map(Rectangle::area).sum();

        let groups = group(changes.clone(), bounds);

        assert!(groups.len() <= 4, "{groups:?}");
        for change in &changes {
            assert!(groups.iter().any(|group| change.is_within(group)));
        }
        let grouped_area: f32 = groups.iter().map(Rectangle::area).sum();
        assert!(
            grouped_area < changed_area * 2.0,
            "{grouped_area} for {changed_area} changed: {groups:?}"
        );
    }

    #[test]
    fn far_apart_changes_stay_separate() {
        let bounds = rect(0.0, 0.0, 1600.0, 1200.0);
        let groups = group(
            vec![rect(10.0, 10.0, 20.0, 20.0), rect(1500.0, 1100.0, 20.0, 20.0)],
            bounds,
        );

        assert_eq!(groups.len(), 2);
    }

    #[test]
    fn regions_outside_the_bounds_are_dropped_and_clipped() {
        let bounds = rect(0.0, 0.0, 100.0, 100.0);
        let groups = group(
            vec![rect(-50.0, -50.0, 10.0, 10.0), rect(90.0, 90.0, 40.0, 40.0)],
            bounds,
        );

        assert_eq!(groups, vec![rect(90.0, 90.0, 10.0, 10.0)]);
    }
}
