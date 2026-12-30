use crate::Rect;

/// 合并到这么多个矩形为止。再多的话，逐个矩形重画、拷贝、报给合成器的固定开销超过多画几块的
/// 开销；少了则相距很远的两小块被并成一个大框（比如列表顶部和状态栏同时变）。
const MAX_RECTS: usize = 8;

/// 一帧里变了的区域：互不重叠的几个矩形（每块逐个重画，重叠的地方会画两遍；整窗挪动的条目
/// 新旧位置一叠，叠出来的面积能比整个窗口还大）。严丝合缝拼得成一块的就并：重画一块要把界面走一遍，
/// 整屏的格子一起变时并成一块只走一遍。超过上限时把「并起来多出的面积最少」的两块并掉，而不是直接
/// 并成一个外框：滚动时露出的一条和远处一两行的变化并成外框，等于整块重画。
#[derive(Clone, Debug, Default)]
pub struct Damage {
    rects: Vec<Rect>,
}

impl Damage {
    pub fn add(&mut self, rect: Rect) {
        if rect.is_empty() {
            return;
        }
        self.rects.retain(|existing| !rect.contains_rect(*existing));
        let known = self.rects.len();
        self.add_uncovered(rect, 0);
        for piece in self.rects.split_off(known) {
            self.join(piece);
        }
        while self.rects.len() > MAX_RECTS {
            self.merge_cheapest_pair();
        }
    }

    /// 记下 `rect` 里 `rects[from..]` 都没盖住的那几块。同一次减出来的几块互不重叠，后记的
    /// 那块再拿它们比一遍也不会少什么。
    fn add_uncovered(&mut self, rect: Rect, from: usize) {
        let overlapping = self.rects[from..]
            .iter()
            .position(|existing| existing.intersects(rect));
        match overlapping {
            None => self.rects.push(rect),
            Some(offset) => {
                let existing = self.rects[from + offset];
                for piece in rect.minus(existing) {
                    self.add_uncovered(piece, from + offset + 1);
                }
            }
        }
    }

    pub fn extend(&mut self, other: &Damage) {
        for rect in &other.rects {
            self.add(*rect);
        }
    }

    /// 读底下像素的控件（背后模糊）：`backdrops` 是各块玻璃和它要读的一圈。有区域碰到玻璃，它要读的那一圈就整块
    /// 记成一个矩形：那一圈必须和玻璃在同一次重画里先画好，分在两块里先后画的话，后画的那块会读到已经盖上玻璃的
    /// 像素。碰到这一圈的别的区域只切掉圈里那部分，圈外的照旧各画各的：并成外框的话，挨着玻璃的一条长长的滚动条
    /// 连着整页都得重画。几圈叠着的并成一块；整块重画的一圈盖到别的玻璃，那块玻璃也要重画，它的一圈也整块记。
    /// 要在这一帧所有区域都记完以后调用。
    pub fn absorb(&mut self, backdrops: &[(Rect, Rect)]) {
        let mut wholes: Vec<Rect> = Vec::new();
        while let Some((_, region)) = backdrops.iter().find(|(glass, region)| {
            !wholes.iter().any(|whole| whole.contains_rect(*region))
                && self
                    .rects
                    .iter()
                    .chain(&wholes)
                    .any(|rect| rect.intersects(*glass))
        }) {
            let mut merged = *region;
            while let Some(index) = wholes.iter().position(|whole| whole.intersects(merged)) {
                merged = merged.union(wholes.swap_remove(index));
            }
            wholes.push(merged);
        }
        for whole in &wholes {
            let rects = std::mem::take(&mut self.rects);
            self.rects = rects
                .into_iter()
                .flat_map(|rect| rect.minus(*whole))
                .filter(|piece| !piece.is_empty())
                .collect();
        }
        self.rects.extend(wholes);
        while self.rects.len() > MAX_RECTS {
            self.merge_cheapest_pair();
        }
    }

    pub fn rects(&self) -> &[Rect] {
        &self.rects
    }

    pub fn is_empty(&self) -> bool {
        self.rects.is_empty()
    }

    pub fn clear(&mut self) {
        self.rects.clear();
    }

    pub fn bounds(&self) -> Rect {
        self.rects
            .iter()
            .fold(Rect::default(), |bounds, rect| bounds.union(*rect))
    }

    /// 放进 `rect`（和已有的都不重叠）；和哪一块拼得成一整块就并起来，并好的接着看别的。
    fn join(&mut self, mut rect: Rect) {
        let fits =
            |other: &Rect, rect: Rect| other.union(rect).area() == other.area() + rect.area();
        while let Some(index) = self.rects.iter().position(|other| fits(other, rect)) {
            rect = rect.union(self.rects.swap_remove(index));
        }
        self.rects.push(rect);
    }

    fn merge_cheapest_pair(&mut self) {
        let mut best = (0, 1, i64::MAX);
        for first in 0..self.rects.len() {
            for second in first + 1..self.rects.len() {
                let a = self.rects[first];
                let b = self.rects[second];
                let extra = a.union(b).area() - a.area() - b.area();
                if extra < best.2 {
                    best = (first, second, extra);
                }
            }
        }
        let second = self.rects.swap_remove(best.1);
        let mut merged = self.rects.swap_remove(best.0).union(second);
        // 外框会碰到别的块：一起并进来，并完的各块照样互不重叠，块数一定变少。
        while let Some(index) = self.rects.iter().position(|rect| rect.intersects(merged)) {
            merged = merged.union(self.rects.swap_remove(index));
        }
        self.join(merged);
    }
}

#[cfg(test)]
mod tests {
    use super::{Damage, MAX_RECTS};
    use crate::Rect;

    #[test]
    fn rects_inside_existing_damage_are_dropped() {
        let mut damage = Damage::default();
        damage.add(Rect::new(0, 0, 100, 100));
        damage.add(Rect::new(10, 10, 5, 5));
        assert_eq!(damage.rects(), &[Rect::new(0, 0, 100, 100)]);
    }

    #[test]
    fn a_table_changing_all_over_is_one_piece() {
        let mut damage = Damage::default();
        for cell in 0..600 {
            damage.add(Rect::new(cell % 20 * 40, cell / 20 * 20, 40, 20));
        }
        assert_eq!(damage.rects(), &[Rect::new(0, 0, 800, 600)]);
    }

    #[test]
    fn the_ring_around_a_touched_glass_is_repainted_in_one_piece() {
        let glass = Rect::new(100, 100, 50, 30);
        let backdrop = glass.inset(-20);
        let mut damage = Damage::default();
        damage.add(Rect::new(140, 110, 40, 10));
        damage.add(Rect::new(60, 90, 30, 30));
        damage.add(Rect::new(400, 400, 10, 10));
        damage.absorb(&[(glass, backdrop)]);
        let containing: Vec<&Rect> = damage
            .rects()
            .iter()
            .filter(|rect| rect.intersects(backdrop))
            .collect();
        assert_eq!(containing.len(), 1, "{:?}", damage.rects());
        assert!(containing[0].contains_rect(backdrop));
        assert!(damage.rects().contains(&Rect::new(400, 400, 10, 10)));

        let mut untouched = Damage::default();
        untouched.add(Rect::new(0, 0, 10, 10));
        untouched.absorb(&[(glass, backdrop)]);
        assert_eq!(untouched.rects(), &[Rect::new(0, 0, 10, 10)]);
    }

    #[test]
    fn a_long_strip_reaching_into_the_ring_keeps_its_part_outside_apart() {
        // 顶栏的玻璃读它下面一圈，右边滚动条的滑块那一长条刚好伸进这一圈：只切掉伸进去的那一截，不并成整页的外框。
        let glass = Rect::new(0, 0, 300, 40);
        let ring = Rect::new(0, 0, 300, 60);
        let mut damage = Damage::default();
        damage.add(Rect::new(0, 0, 300, 40));
        damage.add(Rect::new(290, 50, 10, 400));
        damage.absorb(&[(glass, ring)]);
        assert!(damage.rects().contains(&ring), "{:?}", damage.rects());
        assert!(damage.rects().contains(&Rect::new(290, 60, 10, 390)));
        let area: i64 = damage.rects().iter().map(|rect| rect.area()).sum();
        assert_eq!(area, ring.area() + 10 * 390);
    }

    #[test]
    fn rings_that_overlap_or_reach_another_glass_become_one() {
        // 两页的顶栏挨着（换页滑的时候）：只有左边那块被碰到，它的一圈盖到右边那块玻璃，右边那块也要重画。
        let (left, right) = (Rect::new(0, 0, 50, 20), Rect::new(60, 0, 50, 20));
        let (left_ring, right_ring) = (Rect::new(0, 0, 70, 40), Rect::new(40, 0, 90, 40));
        let mut damage = Damage::default();
        damage.add(Rect::new(5, 5, 10, 10));
        damage.add(Rect::new(400, 400, 10, 10));
        damage.absorb(&[(right, right_ring), (left, left_ring)]);
        assert!(
            damage.rects().contains(&left_ring.union(right_ring)),
            "{:?}",
            damage.rects()
        );
        assert_eq!(damage.rects().len(), 2);
    }

    #[test]
    fn no_pixel_is_repainted_twice_and_none_is_missed() {
        // 挪动的条目新旧位置交叠着记进来，超过上限时还要并。
        let mut seed = 7_u32;
        let mut next = |limit: i32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) as i32 % limit
        };
        let mut damage = Damage::default();
        let mut added = Vec::new();
        for _ in 0..40 {
            let rect = Rect::new(next(90), next(90), next(40) + 1, next(40) + 1);
            damage.add(rect);
            added.push(rect);
            for (index, first) in damage.rects().iter().enumerate() {
                for second in &damage.rects()[index + 1..] {
                    assert!(!first.intersects(*second), "{first:?} 和 {second:?} 重叠");
                }
            }
            for rect in &added {
                for (x, y) in (rect.x..rect.right())
                    .flat_map(|x| (rect.y..rect.bottom()).map(move |y| (x, y)))
                {
                    let pixel = Rect::new(x, y, 1, 1);
                    assert!(
                        damage.rects().iter().any(|part| part.contains_rect(pixel)),
                        "({x}, {y}) 漏了"
                    );
                }
            }
        }
    }

    #[test]
    fn overflow_merges_neighbours_and_keeps_distant_rects_apart() {
        let mut damage = Damage::default();
        // 顶部一排挨着的小块，底部远处单独一块。
        for index in 0..MAX_RECTS as i32 {
            damage.add(Rect::new(index * 12, 0, 10, 10));
        }
        let far = Rect::new(0, 1000, 10, 10);
        damage.add(far);
        assert_eq!(damage.rects().len(), MAX_RECTS);
        assert!(damage.rects().contains(&far));
        let covered: i64 = damage.rects().iter().map(Rect::area).sum();
        assert!(covered < 1000, "并掉的应该是挨着的两块，实际覆盖 {covered}");
    }
}
