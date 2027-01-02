//! 测试用的画布：一张；或者像直接交给合成器的图那样几张轮着画（[`Sheet::taking_turns`]）：拿到的那张上次画过以后变过的
//! 地方都是旧的。这里只留一张、把那些地方涂脏，该补的没补上就露馅。
//! 整套测试轮着画跑一遍：`TONDO_SHEETS=3 cargo test -p tondo-ui --lib`，只有断言「只重画这一小条」的过不去。

use std::collections::VecDeque;

use tondo::{Canvas, Color, Damage, PaintTarget, Painting, Rect, Shift};

const DIRT: Color = Color::rgba(1.0, 0.0, 1.0, 1.0);

pub(super) struct Sheet {
    canvas: Canvas,
    /// 几张轮着画。
    turns: usize,
    /// 最近几帧变了的，轮到的那张上都没有。
    recent: VecDeque<Damage>,
    missing: Damage,
}

impl Sheet {
    pub(super) fn new(width: u32, height: u32) -> Self {
        let turns = std::env::var("TONDO_SHEETS").map_or(1, |turns| turns.parse().expect("张数"));
        Self::taking_turns(turns, width, height)
    }

    pub(super) fn taking_turns(turns: usize, width: u32, height: u32) -> Self {
        Self {
            canvas: Canvas::new(width, height),
            turns,
            recent: VecDeque::new(),
            missing: Damage::default(),
        }
    }

    /// `width`×`height` 的空画布，也是这么多张轮着。
    pub(super) fn another(&self, width: u32, height: u32) -> Self {
        Self::taking_turns(self.turns, width, height)
    }

    /// 屏幕上的。
    pub(super) fn shown(&self) -> &Canvas {
        &self.canvas
    }

    /// 画一帧：返回画以前屏幕上的像素，和报出来的变化。
    pub(super) fn frame(
        &mut self,
        paint: impl FnOnce(&mut dyn PaintTarget, &mut Damage),
    ) -> (Vec<u8>, Damage) {
        let before = self.canvas.pixels().to_vec();
        self.missing.clear();
        for damage in &self.recent {
            self.missing.extend(damage);
        }
        let mut damage = Damage::default();
        paint(self, &mut damage);
        if !damage.is_empty() {
            self.recent.push_back(damage.clone());
            if self.recent.len() >= self.turns {
                self.recent.pop_front();
            }
        }
        (before, damage)
    }
}

impl PaintTarget for Sheet {
    fn bounds(&self) -> Rect {
        self.canvas.bounds()
    }

    fn fresh(&self) -> bool {
        self.canvas.fresh()
    }

    fn missing(&self) -> &[Rect] {
        self.missing.rects()
    }

    fn shift_pixels(&mut self, area: Rect, shift: Shift) -> Rect {
        match self.turns {
            1 => self.canvas.shift_pixels(area, shift),
            _ => area,
        }
    }

    fn painting(&mut self) -> Painting<'_> {
        for missing in self.missing.rects() {
            self.canvas.painter(*missing).clear(*missing, DIRT);
        }
        self.missing.clear();
        self.canvas.painting()
    }
}
