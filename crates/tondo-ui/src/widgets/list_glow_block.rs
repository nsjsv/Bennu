//! 一块光怎么动：从一行到另一行时拉长、变细、收回来。

use std::ops::Range;

use tondo::{Rect, Spring};

use crate::widgets::jelly::{JellySpan, BOUNCE};

/// Ctrl 点加上的那块从原来那块里分出来：舌头伸出原来那块多远、多粗（行或列，整格是 1）；飞的那
/// 一滴多长、多粗；到了撑开时最多鼓到几倍粗；原来那块被拽的那一头甩出去多快（行或列每秒）。
pub(super) const REACH: f64 = 0.85;
pub(super) const TONGUE: f64 = 0.55;
const DROP_LENGTH: f64 = 0.6;
const DROP_GIRTH: f64 = 0.38;
const BULGE: f64 = 1.04;
pub(super) const TUG: f64 = 18.0;

/// 从别的块分出来的那块这一趟，三段，每段都是弹簧（中途又换了选中，这一趟作废，直接朝新的地方去）：
/// 1. 拽：从原来那块里朝目标伸出一条细一点的舌头，后头还埋在原来那块里；原来那块被拽的那一头也
///    鼓出去再弹回来；
/// 2. 飞：舌头掐断成一滴（矮一截、窄成四成），慢一点滑到目标那一格，看得清；
/// 3. 填：到了撑开，填满那一格，冲过头一点再落回。
pub(super) struct Trip {
    /// 最后要占的上下边、左右边（按行高、按列）。
    pub(super) rows: (f64, f64),
    pub(super) columns: (f64, f64),
    /// 沿哪根轴走（竖着走是真），往大的那边走（往下、往右是真），舌头伸到哪。
    pub(super) vertical: bool,
    pub(super) forward: bool,
    pub(super) reach: f64,
    pub(super) stage: Stage,
    /// 横过来的粗细是整格的几成。
    pub(super) girth: Spring,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Stage {
    Pull,
    Fly,
    Fill,
}

/// 一块底色：要占的条目，上下边（按行高算）、左右边（第几列），淡入淡出。
pub(super) struct Block {
    pub(super) key: u64,
    pub(super) items: Range<usize>,
    pub(super) rows: JellySpan,
    pub(super) columns: JellySpan,
    pub(super) shown: Spring,
    /// 从别的块分出来、还在路上。
    pub(super) trip: Option<Trip>,
    /// 排列变了、选中没变：贴着它的条目走（[`List::ride_glows`]），条目到了才停。
    pub(super) riding: bool,
}

impl Block {
    pub(super) fn look(&self, unit: (f64, f64)) -> (Rect, u8) {
        let (mut top, mut bottom) = self.rows.edges();
        let (mut left, mut right) = self.columns.edges();
        if let Some(trip) = &self.trip {
            // 横过来那个方向绕中心缩放：竖着走的变窄、横着走的变矮。
            let girth = trip.girth.value().clamp(0.0, BULGE);
            if trip.vertical {
                let (center, half) = ((left + right) / 2.0, (right - left) / 2.0 * girth);
                (left, right) = (center - half, center + half);
            } else {
                let (center, half) = ((top + bottom) / 2.0, (bottom - top) / 2.0 * girth);
                (top, bottom) = (center - half, center + half);
            }
        }
        let pixel = |value: f64, unit: f64| (value * unit).round() as i32;
        let rect = Rect::from_edges(
            pixel(left, unit.0),
            pixel(top, unit.1),
            pixel(right, unit.0),
            pixel(bottom, unit.1),
        );
        let alpha = (self.shown.value().clamp(0.0, 1.0) * 255.0).round() as u8;
        (rect, alpha)
    }

    /// 要去的地方：在路上的按这一趟最后要占的算。
    pub(super) fn aimed(&self) -> ((f64, f64), (f64, f64)) {
        match &self.trip {
            Some(trip) => (trip.rows, trip.columns),
            None => (self.rows.target(), self.columns.target()),
        }
    }

    pub(super) fn step(&mut self, seconds: f64) {
        self.rows.step(seconds);
        self.columns.step(seconds);
        self.shown.step(seconds);
        if let Some(trip) = &mut self.trip {
            trip.girth.step(seconds);
        }
        self.advance_trip();
    }

    /// 这一段走得差不多了就换下一段。
    fn advance_trip(&mut self) {
        let Some(trip) = &mut self.trip else {
            return;
        };
        let (along, across) = match trip.vertical {
            true => (&mut self.rows, &mut self.columns),
            false => (&mut self.columns, &mut self.rows),
        };
        let (along_end, across_end) = match trip.vertical {
            true => (trip.rows, trip.columns),
            false => (trip.columns, trip.rows),
        };
        let middle = |(start, end): (f64, f64)| (start + end) / 2.0;
        match trip.stage {
            Stage::Pull => {
                let (start, end) = along.edges();
                let lead = if trip.forward { end } else { start };
                if (trip.reach - lead).abs() < 0.3 * REACH {
                    trip.stage = Stage::Fly;
                    let center = middle(along_end);
                    along.drift_to(center - DROP_LENGTH / 2.0, center + DROP_LENGTH / 2.0);
                    across.drift_to(across_end.0, across_end.1);
                    trip.girth.set_target(DROP_GIRTH);
                }
            }
            Stage::Fly => {
                let near = (middle(along.edges()) - middle(along_end)).abs() < 0.2
                    && (middle(across.edges()) - middle(across_end)).abs() < 0.2;
                if near {
                    trip.stage = Stage::Fill;
                    along.move_to(along_end.0, along_end.1);
                    trip.girth.retune(BOUNCE);
                    trip.girth.set_target(1.0);
                }
            }
            Stage::Fill => {
                if along.is_settled() && across.is_settled() && trip.girth.is_settled() {
                    self.trip = None;
                }
            }
        }
    }

    /// 一列多宽、一行多高从 `from` 换成了 `to`（物理像素，列表↔网格）：现在的位置按新的单位重算，屏幕上
    /// 还在原地，再从这里走到新的样子。
    pub(super) fn rescale(&mut self, from: (f64, f64), to: (f64, f64)) {
        let (top, bottom) = self.rows.edges();
        let (left, right) = self.columns.edges();
        let (across, down) = (from.0 / to.0, from.1 / to.1);
        self.rows.jump_to(top * down, bottom * down);
        self.columns.jump_to(left * across, right * across);
    }

    pub(super) fn is_settled(&self) -> bool {
        self.rows.is_settled()
            && self.columns.is_settled()
            && self.shown.is_settled()
            && self.trip.is_none()
    }
}
