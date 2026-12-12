use crate::Rect;

/// 合并到这么多个矩形为止。再多的话，逐个矩形重画、拷贝、报给合成器的固定开销超过多画几块的
/// 开销；少了则相距很远的两小块被并成一个大框（比如列表顶部和状态栏同时变）。
const MAX_RECTS: usize = 8;

/// 一帧里变了的区域。超过上限时把「并起来多出的面积最少」的两块并掉，而不是直接并成一个
/// 外框：滚动时露出的一条和远处一两行的变化并成外框，等于整块重画。
#[derive(Clone, Debug, Default)]
pub struct Damage {
    rects: Vec<Rect>,
}

impl Damage {
    pub fn add(&mut self, rect: Rect) {
        if rect.is_empty()
            || self
                .rects
                .iter()
                .any(|existing| existing.contains_rect(rect))
        {
            return;
        }
        self.rects.retain(|existing| !rect.contains_rect(*existing));
        self.rects.push(rect);
        while self.rects.len() > MAX_RECTS {
            self.merge_cheapest_pair();
        }
    }

    pub fn extend(&mut self, other: &Damage) {
        for rect in &other.rects {
            self.add(*rect);
        }
    }

    /// 只要有区域碰到 `trigger`，就把碰到 `region` 的区域连同 `region` 合成一块。背后模糊要读
    /// 玻璃（`trigger`）外面一圈（`region`）的像素，那一圈必须和玻璃在同一次重画里先画好；分在
    /// 两块里先后画的话，后画的那块会读到已经盖上玻璃的像素。要在这一帧所有区域都记完以后调用。
    pub fn absorb(&mut self, trigger: Rect, region: Rect) {
        if !self.rects.iter().any(|rect| rect.intersects(trigger)) {
            return;
        }
        let mut merged = region;
        loop {
            let before = merged;
            for rect in &self.rects {
                if rect.intersects(merged) {
                    merged = merged.union(*rect);
                }
            }
            if merged == before {
                break;
            }
        }
        self.rects.retain(|rect| !rect.intersects(merged));
        self.add(merged);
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
        let merged = self.rects[best.0].union(second);
        self.rects.swap_remove(best.0);
        self.add(merged);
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
    fn absorbing_pulls_everything_around_the_glass_into_one_rect() {
        let glass = Rect::new(100, 100, 50, 30);
        let backdrop = glass.inset(-20);
        let mut damage = Damage::default();
        damage.add(Rect::new(140, 110, 40, 10));
        damage.add(Rect::new(60, 90, 30, 30));
        damage.add(Rect::new(400, 400, 10, 10));
        damage.absorb(glass, backdrop);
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
        untouched.absorb(glass, backdrop);
        assert_eq!(untouched.rects(), &[Rect::new(0, 0, 10, 10)]);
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
