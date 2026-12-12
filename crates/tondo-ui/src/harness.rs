//! 测试用的窗口：按帧推、发输入，每一帧都核对控件层的两条不变量：
//! 1. 一帧里变了的像素全都落在报给合成器的区域里；
//! 2. 按区域画出来的画面，和此刻整窗从头画的一模一样。

use std::time::{Duration, Instant};

use tondo::{
    Application, Canvas, Damage, FrameContext, InputEvent, PointerButton, Rect, ScrollDelta, Size,
    WindowRequests,
};

use super::Runtime;
use crate::App;

const SETTLE_FRAMES: usize = 240;

pub(super) struct Harness<A: App> {
    pub(super) runtime: Runtime<A>,
    canvas: Canvas,
    pub(super) now: Instant,
    frames: usize,
}

impl<A: App> Harness<A> {
    pub(super) fn new(app: A, width: u32, height: u32) -> Self {
        let mut runtime = Runtime::new(app);
        runtime.configure(Size { width, height }, 1.0);
        Self {
            runtime,
            canvas: Canvas::new(width, height),
            now: Instant::now(),
            frames: 0,
        }
    }

    pub(super) fn send(&mut self, event: InputEvent) {
        self.runtime.test_clock = Some(self.now);
        self.runtime.input(event, &mut WindowRequests::default());
    }

    pub(super) fn click(&mut self, x: f64, y: f64) {
        self.send(InputEvent::PointerMoved { x, y });
        self.send(InputEvent::PointerPressed {
            x,
            y,
            button: PointerButton::Primary,
        });
        self.send(InputEvent::PointerReleased {
            x,
            y,
            button: PointerButton::Primary,
        });
    }

    pub(super) fn settle(&mut self) {
        for _ in 0..SETTLE_FRAMES {
            if !self.runtime.wants_frame() {
                return;
            }
            self.frame();
        }
        let runtime = &self.runtime;
        panic!(
            "{SETTLE_FRAMES} 帧以后还在要帧：描述过期 {}，整窗重画 {}，要重排 {}，有变化 {}，在动 {}",
            runtime.view_stale,
            runtime.full_repaint,
            runtime.tree.needs_layout(),
            runtime.tree.has_damage(),
            runtime.tree.is_animating()
        );
    }

    pub(super) fn frame(&mut self) -> Damage {
        let before = self.canvas.pixels().to_vec();
        let mut damage = Damage::default();
        let frame = FrameContext {
            now: self.now,
            previous_frame: Duration::ZERO,
        };
        self.runtime.paint(frame, &mut self.canvas, &mut damage);
        self.now += Duration::from_micros(16_667);
        self.frames += 1;
        let width = self.canvas.width();
        for (index, (old, new)) in before
            .as_chunks::<4>()
            .0
            .iter()
            .zip(self.canvas.pixels().as_chunks::<4>().0)
            .enumerate()
        {
            if old != new {
                let (x, y) = (
                    (index as u32 % width) as f64 + 0.5,
                    (index as u32 / width) as f64 + 0.5,
                );
                assert!(
                    damage.rects().iter().any(|rect| rect.contains(x, y)),
                    "第 {} 帧：({x}, {y}) 变了却没报，报的是 {:?}",
                    self.frames,
                    damage.rects()
                );
            }
        }
        let mut reference = Canvas::new(width, self.canvas.height());
        self.runtime.paint_all(&mut reference);
        if let Some(index) = self
            .canvas
            .pixels()
            .as_chunks::<4>()
            .0
            .iter()
            .zip(reference.pixels().as_chunks::<4>().0)
            .position(|(got, wanted)| got != wanted)
        {
            panic!(
                "第 {} 帧：像素 ({}, {}) 和整窗重画不一样",
                self.frames,
                index as u32 % width,
                index as u32 / width
            );
        }
        damage
    }

    /// 窗口里某一点下面最深的那个节点的范围。
    pub(super) fn bounds_at(&self, x: f64, y: f64) -> Rect {
        let path = self.runtime.tree.hit(x, y);
        self.runtime.tree.bounds(*path.last().expect("点在窗口里"))
    }
}

impl<A: App> Harness<A> {
    pub(super) fn frames(&mut self, count: usize) {
        for _ in 0..count {
            self.frame();
        }
    }

    /// 像平台那样等到应用要的时间再画一帧（中间不画）。
    pub(super) fn wait_for_wakeup(&mut self) {
        let at = self.runtime.next_wakeup().expect("有定时");
        self.now = self.now.max(at);
        self.frame();
    }

    pub(super) fn wheel(&mut self, x: f64, y: f64, steps: f64) {
        self.send(InputEvent::Scroll {
            x,
            y,
            delta: ScrollDelta::Steps(steps),
        });
    }

    /// 画布上某个像素（预乘的 RGBA）。
    pub(super) fn pixel(&self, x: i32, y: i32) -> [u8; 4] {
        let index = (y as usize * self.canvas.width() as usize + x as usize) * 4;
        self.canvas.pixels()[index..index + 4]
            .try_into()
            .expect("四个字节")
    }

    /// 上一帧真正重画了的区域（不含挪像素的那块）。
    pub(super) fn repainted(&self) -> &Damage {
        &self.runtime.repainted
    }
}
