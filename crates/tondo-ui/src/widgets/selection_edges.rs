//! 选中底色两头的动作：开头、结尾那两道边各用一根弹簧跟着滑到新地方；刚选上（双击、全选）两头从光标正画着的地方
//! 出发往外展开；不选了马上没。能选的段落、只读的 Markdown、编辑器、输入框都用这一份。
//!
//! 只滑横着的位置：头一行开头那道边、末一行结尾那道边换成正滑到的地方，中间的行照排好的画。

use tondo::{Rect, Spring, SpringParams};

#[derive(Default)]
pub(crate) struct SelectionEdges {
    /// 开头、结尾那两道边的横坐标。
    ends: Option<[Spring; 2]>,
}

impl SelectionEdges {
    /// 两头要到的横坐标（`None` 是没选中）。刚选上时从 `from`（光标正画着的横坐标）出发。
    pub(crate) fn aim(&mut self, targets: Option<[f32; 2]>, from: f32) {
        let Some(targets) = targets else {
            self.ends = None;
            return;
        };
        let ends = self.ends.get_or_insert_with(|| {
            [from, from].map(|from| Spring::new(f64::from(from), SpringParams::MOTION))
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
            Some(ends) => ends
                .each_ref()
                .map(|spring| (spring.value() * 8.0).round() as i32),
            None => [i32::MIN; 2],
        }
    }

    /// 选中底色每一行的左、上、右、下（和 `spans` 同一套坐标）：头一行开头那道边、末一行结尾那道边换成正滑到的地方。
    /// 哪道是开头、结尾按离目标近的认，从右往左排的字也对。
    pub(crate) fn rows(&self, spans: &[Rect]) -> Vec<[f32; 4]> {
        self.rows_in_sight(spans, [true, true])
    }

    /// 同 [`Self::rows`]，`spans` 只是看得见的那几行：`ends` 说选中的开头、结尾在不在里面，不在的那头照排好的。
    pub(crate) fn rows_in_sight(
        &self,
        spans: &[Rect],
        [starts, stops]: [bool; 2],
    ) -> Vec<[f32; 4]> {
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
        if let Some([start, end]) = &self.ends {
            if let Some(first) = rows.first_mut().filter(|_| starts) {
                slide(first, start.target() as f32, start.value() as f32);
            }
            if let Some(last) = rows.last_mut().filter(|_| stops) {
                slide(last, end.target() as f32, end.value() as f32);
            }
        }
        for row in &mut rows {
            if row[0] > row[2] {
                row.swap(0, 2);
            }
        }
        rows
    }
}

/// 一行底色上离 `target` 近的那道边换成正滑到的地方 `at`。
fn slide(row: &mut [f32; 4], target: f32, at: f32) {
    let side = match (row[0] - target).abs() <= (row[2] - target).abs() {
        true => 0,
        false => 2,
    };
    row[side] = at;
}
