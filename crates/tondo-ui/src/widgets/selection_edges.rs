//! 选中底色两头的动作：开头、结尾那两道边各用一根弹簧跟着滑到新地方；刚选上（双击、全选）两头从光标正画着的地方
//! 出发往外展开；不选了马上没。能选的段落、只读的 Markdown、编辑器、输入框都用这一份。
//!
//! 只滑横着的位置：头一行开头那道边、末一行结尾那道边换成正滑到的地方，中间的行照排好的画。

use std::ops::Range;

use tondo::{Paragraph, Rect, Spring, SpringParams};

#[derive(Default)]
pub(crate) struct SelectionEdges {
    /// 开头、结尾那两道边的横坐标。
    ends: Option<[Spring; 2]>,
}

impl SelectionEdges {
    /// 两头要到的横坐标（`None` 是没选中）。刚选上时从 `from`（光标正画着的横坐标）出发，别的时候不问它：问一个字在哪
    /// 要把那一行摆出来，拖着改窗口的宽时满篇没选中的段落每帧都来一遍。
    pub(crate) fn aim(&mut self, targets: Option<[f32; 2]>, from: impl FnOnce() -> f32) {
        let Some(targets) = targets else {
            self.ends = None;
            return;
        };
        let ends = self.ends.get_or_insert_with(|| {
            let from = f64::from(from());
            [from, from].map(|from| Spring::new(from, SpringParams::MOTION))
        });
        for (spring, target) in ends.iter_mut().zip(targets) {
            spring.set_target(f64::from(target));
        }
    }

    /// 直接到位，不滑（看不见的、换了排法的）。
    pub(crate) fn land(&mut self) {
        for spring in self.ends.iter_mut().flatten() {
            spring.jump_to(spring.target());
        }
    }

    /// 两道边现在在哪、要到哪（测试看）。
    #[cfg(test)]
    pub(crate) fn probe(&self) -> Option<[(f32, f32); 2]> {
        self.ends.as_ref().map(|ends| {
            ends.each_ref()
                .map(|spring| (spring.value() as f32, spring.target() as f32))
        })
    }

    /// 两道边要到的横坐标（测试看）。
    #[cfg(test)]
    pub(crate) fn targets(&self) -> Option<[f32; 2]> {
        self.ends
            .as_ref()
            .map(|ends| ends.each_ref().map(|spring| spring.target() as f32))
    }

    pub(crate) fn is_some(&self) -> bool {
        self.ends.is_some()
    }

    pub(crate) fn springs(&mut self) -> impl Iterator<Item = &mut Spring> {
        self.ends.iter_mut().flatten()
    }

    /// 推一帧，返回还在不在动。
    pub(crate) fn step(&mut self, seconds: f64) -> bool {
        let mut running = false;
        for spring in self.springs() {
            spring.step(seconds);
            running |= !spring.is_settled();
        }
        running
    }

    /// 两道边现在画在哪（八分之一像素一档）：和上一帧比，变了才重画。没选中是 `i32::MIN`。
    pub(crate) fn places(&self) -> [i32; 2] {
        match &self.ends {
            Some(ends) => ends.each_ref().map(eighths),
            None => [i32::MIN; 2],
        }
    }

    /// `paragraph` 里选中 `range` 的底色每一行的左、上、右、下（见 [`Self::rows`]）。
    pub(crate) fn rows_of(&self, paragraph: &Paragraph, range: Range<usize>) -> Vec<[f32; 4]> {
        let tops = [range.start, range.end].map(|byte| paragraph.caret(byte).top);
        self.rows(&paragraph.spans(range), tops)
    }

    /// 选中底色每一行的左、上、右、下（和 `spans` 同一套坐标）：开头、结尾各自那一行的那道边离排好的地方还差多远就画
    /// 偏多远。`tops` 是两头那两行的上沿；那一行不在 `spans` 里（看不见，或者结尾正好在下一行最前面、那一行没有底色）的
    /// 不动别的行。哪道是开头、结尾按离目标近的认，从右往左排的字也对。
    pub(crate) fn rows(&self, spans: &[Rect], tops: [f32; 2]) -> Vec<[f32; 4]> {
        let mut rows: Vec<[f32; 4]> = spans
            .iter()
            .map(|span| {
                [
                    span.x as f32,
                    span.y as f32,
                    span.right() as f32,
                    span.bottom() as f32,
                ]
            })
            .collect();
        let Some(ends) = &self.ends else {
            return rows;
        };
        let holds = |span: &Rect, top: f32| (span.y as f32 - top).abs() < span.height as f32 / 2.0;
        let on = [
            spans.iter().position(|span| holds(span, tops[0])),
            spans.iter().rposition(|span| holds(span, tops[1])),
        ];
        for (index, spring) in on.into_iter().zip(ends) {
            let Some(index) = index else {
                continue;
            };
            let target = spring.target() as f32;
            let away = |edge: i32| (edge as f32 - target).abs();
            let side = match away(spans[index].x) <= away(spans[index].right()) {
                true => 0,
                false => 2,
            };
            rows[index][side] += eighths(spring) as f32 / 8.0 - target;
        }
        for row in &mut rows {
            if row[0] > row[2] {
                row.swap(0, 2);
            }
        }
        rows
    }
}

/// 画在八分之一像素的哪一档：看变没变、画都照它，差得不到一档的不会画得不一样。
fn eighths(spring: &Spring) -> i32 {
    (spring.value() * 8.0).round() as i32
}

#[cfg(test)]
mod tests {
    use tondo::{FontWeight, TextSystem};

    use super::SelectionEdges;

    #[test]
    fn where_to_start_from_is_asked_only_when_something_gets_selected() {
        let mut edges = SelectionEdges::default();
        edges.aim(None, || unreachable!("没选中"));
        edges.aim(Some([10.0, 20.0]), || 15.0);
        edges.aim(Some([10.0, 30.0]), || unreachable!("早就选上了"));
        assert_eq!(edges.targets(), Some([10.0, 30.0]));
    }

    /// 从第一行中间选到第二行最前面：第二行没有底色，第一行的底色滑着、停下来都从选中的那个字开始，停下来和排好的一样。
    #[test]
    fn an_end_before_the_first_letter_of_a_row_leaves_the_row_above_alone() {
        let mut text = TextSystem::new();
        let paragraph = text.paragraph("letters\nmore", 16.0, FontWeight::Regular, None);
        let range = 3..8;
        let mut edges = SelectionEdges::default();
        let ends = [range.start, range.end].map(|byte| paragraph.caret(byte).x.round());
        edges.aim(Some(ends), || 40.0);
        let spans = paragraph.spans(range.clone());
        let [row] = spans[..] else {
            panic!("只有第一行有底色：{spans:?}");
        };
        while edges.step(0.016) {
            let rows = edges.rows_of(&paragraph, range.clone());
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0][2], row.right() as f32, "右边不动");
        }
        assert_eq!(
            edges.rows_of(&paragraph, range),
            [[row.x, row.y, row.right(), row.bottom()].map(|edge| edge as f32)]
        );
    }
}
