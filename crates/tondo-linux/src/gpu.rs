//! 用显卡画时各个窗口共用的：显卡（第一次真要用时才建），和现在该用什么画（应用说的、环境变量盖过的、
//! 显卡用不了时退回 CPU）。

use std::fmt::Display;
use std::sync::Arc;

use tondo::{Application, Rendering};
use tondo_gpu::{wgpu, GpuContext};

pub(crate) struct Gpu {
    /// `TONDO_RENDERER` 给的（排查用）：盖过应用说的。
    forced: Option<Rendering>,
    state: State,
}

enum State {
    /// 还没要过：不碰任何显卡库。
    Idle,
    Ready(Arc<GpuContext>),
    /// 建不起来、丢了、往窗口上交不了：这次运行都用 CPU 画。
    Unusable,
}

impl Gpu {
    pub(crate) fn new() -> Self {
        let forced = match std::env::var("TONDO_RENDERER").as_deref() {
            Ok("gpu") => Some(Rendering::Gpu),
            Ok("cpu") => Some(Rendering::Cpu),
            _ => None,
        };
        Self {
            forced,
            state: State::Idle,
        }
    }

    /// 现在该用哪块显卡画；`None` 是用 CPU 画（应用没要，或者显卡用不了）。第一次要时建显卡：开了 GPU
    /// 的人要的是显卡帮忙，挑强的那块。
    pub(crate) fn wanted(&mut self, app: &dyn Application) -> Option<Arc<GpuContext>> {
        if self.forced.unwrap_or_else(|| app.rendering()) == Rendering::Cpu {
            return None;
        }
        match &self.state {
            State::Ready(context) if context.is_lost() => self.state = State::Unusable,
            State::Ready(context) => return Some(Arc::clone(context)),
            State::Idle => match GpuContext::new(wgpu::PowerPreference::HighPerformance) {
                Ok(context) => {
                    self.state = State::Ready(Arc::clone(&context));
                    return Some(context);
                }
                Err(error) => self.give_up(error),
            },
            State::Unusable => {}
        }
        None
    }

    /// 显卡用不了（建不起来、往窗口上交不了画面）：这次运行都用 CPU 画。
    pub(crate) fn give_up(&mut self, why: impl Display) {
        eprintln!("用显卡画不了，改用 CPU 画：{why}");
        self.state = State::Unusable;
    }
}
