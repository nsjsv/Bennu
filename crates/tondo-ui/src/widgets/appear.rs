//! 弹出来的东西（菜单、对话框、面板、提示）怎么来、怎么走：整块淡入，同时从旁边滑几个像素到位；走的时候照原路
//! 退回去、淡得更快。底、影子、里面的字一起动，大小从头到尾不变：字不跟着缩放，底一缩放两样就对不上
//! （2026-12-21 用户：「弹出和关闭都很诡异，动画不自然」，原来宽、高各自弹、冲过头）。

use tondo::{Spring, SpringParams};

use super::press::quantize;

#[derive(Clone, Copy)]
pub(crate) struct Appear {
    /// 0 不在，1 到位。
    shown: Spring,
}

/// 画出来的样子：来了几成（×4096）。变了才重画。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Appearance(i32);

impl Appear {
    pub(crate) fn hidden() -> Self {
        Self {
            shown: Spring::new(0.0, SpringParams::FADE),
        }
    }

    /// 已经在了。
    pub(crate) fn shown() -> Self {
        Self {
            shown: Spring::new(1.0, SpringParams::FADE),
        }
    }

    /// 还没走完又要来的，从现在的样子接着来。
    pub(crate) fn come(&mut self) {
        self.shown.retune(SpringParams::FADE);
        self.shown.set_target(1.0);
    }

    pub(crate) fn leave(&mut self) {
        self.shown.retune(SpringParams::FADE_OUT);
        self.shown.set_target(0.0);
    }

    pub(crate) fn is_leaving(&self) -> bool {
        self.shown.target() == 0.0
    }

    pub(crate) fn step(&mut self, seconds: f64) {
        self.shown.step(seconds);
    }

    pub(crate) fn is_settled(&self) -> bool {
        self.shown.is_settled()
    }

    pub(crate) fn look(&self) -> Appearance {
        Appearance(quantize(self.shown.value()))
    }
}

impl Appearance {
    pub(crate) const HIDDEN: Self = Self(0);

    /// 走到九成就淡满：最后那一成拖得长，差的那一点淡看不出来，对话框背后的整个窗口却每帧都要为它重画。
    pub(crate) fn opacity(self) -> f32 {
        let shown = self.0 as f32 / 4096.0;
        ((shown / 0.9).min(1.0) * 255.0).round() / 255.0
    }

    /// 从 `distance`（物理像素，负的是从上面、左边来）滑过来，现在离到位还差多少，取整像素：字不糊。
    pub(crate) fn offset(self, distance: f32) -> i32 {
        (distance * (1.0 - self.0 as f32 / 4096.0)).round() as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一直走到停，返回每一帧的样子。
    fn run(appear: &mut Appear) -> Vec<Appearance> {
        let mut looks = Vec::new();
        while !appear.is_settled() {
            appear.step(1.0 / 60.0);
            looks.push(appear.look());
        }
        looks
    }

    #[test]
    fn it_only_moves_towards_its_place_and_leaves_faster_than_it_came() {
        let mut appear = Appear::hidden();
        appear.come();
        let coming = run(&mut appear);
        let offsets: Vec<i32> = coming.iter().map(|look| look.offset(-20.0)).collect();
        assert!(
            offsets.windows(2).all(|pair| pair[0] <= pair[1]),
            "{offsets:?}"
        );
        let end = *coming.last().expect("走了几帧");
        assert_eq!((end.offset(-20.0), end.opacity()), (0, 1.0));

        appear.leave();
        let leaving = run(&mut appear);
        assert!(leaving.len() < coming.len());
        assert_eq!(leaving.last(), Some(&Appearance::HIDDEN));
    }
}
