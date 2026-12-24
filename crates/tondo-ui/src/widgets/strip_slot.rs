//! 一排栏里的一格：开的时候从左边那一栏底下像抽屉一样拉出来，收的时候推回去（[`super::super::sliding`]）。

use tondo::{Spring, SpringParams};

/// 一格占一页的几成、拉出来了几成。
pub(super) struct Drawer {
    pub(super) share: f32,
    open: Spring,
}

impl Drawer {
    pub(super) fn open(share: f32) -> Self {
        Self {
            share,
            open: Spring::new(1.0, SpringParams::REARRANGE),
        }
    }

    pub(super) fn opening(share: f32) -> Self {
        let mut drawer = Self {
            share,
            open: Spring::new(0.0, SpringParams::REARRANGE),
        };
        drawer.open.set_target(1.0);
        drawer
    }

    /// 应用描述着它：没拉到头的接着拉。
    pub(super) fn wanted(&mut self, share: f32) {
        self.share = share;
        self.open.set_target(1.0);
    }

    pub(super) fn shut(&mut self) {
        self.open.set_target(0.0);
    }

    pub(super) fn open_at_once(&mut self) {
        self.open.jump_to(1.0);
    }

    pub(super) fn is_shut(&self) -> bool {
        self.open.is_settled() && self.open.value() == 0.0
    }

    /// 整栏宽 `width` 时露出来多宽。
    pub(super) fn drawn(&self, width: f32) -> f32 {
        (width * self.open.value() as f32).round()
    }

    pub(super) fn is_settled(&self) -> bool {
        self.open.is_settled()
    }

    pub(super) fn step(&mut self, seconds: f64) {
        self.open.step(seconds);
    }
}
