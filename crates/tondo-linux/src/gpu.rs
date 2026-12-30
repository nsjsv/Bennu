//! 用显卡画时各个窗口共用的：显卡（第一次真要用时才建，没有窗口用了就放开），和每个窗口现在该用什么画（应用说的、
//! 环境变量盖过的、显卡用不了时退回 CPU）。
//!
//! 显卡在后台建：加载驱动、编译管线要几十到几百毫秒，放在界面线程上开视频那一下就卡住了。建好以前窗口先用 CPU 画。
//!
//! 显卡整个进程只有一份：设置、选文件的窗口各在自己的线程、自己的连接上，各建一份的话，关掉一个窗口收它那份
//! 时，有的驱动把别的线程正用着的一起清了，程序当场崩掉；管线、图集也不用存两份。

use std::fmt::Display;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Instant;

use tondo::{Application, Rendering, WindowId};
use tondo_gpu::{wgpu, GpuContext};

use crate::motion::Motion;

/// 一个事件循环（一个线程上的窗口们）怎么画。
pub(crate) struct Gpu {
    /// `TONDO_RENDERER` 给的（排查用）：盖过应用说的。
    forced: Option<Rendering>,
}

/// 进程里共用的显卡。建、收都拿着锁：驱动那里不会一个线程在收、另一个在建。
static CARD: Mutex<Card> = Mutex::new(Card {
    event_loops: 0,
    state: State::Idle,
});

struct Card {
    /// 几个事件循环在用。都结束了就收掉显卡，下一个从头来。
    event_loops: usize,
    state: State,
}

enum State {
    /// 还没要过，或者窗口都不用它了：不碰任何显卡库。
    Idle,
    Opening(JoinHandle<()>),
    Ready(Arc<GpuContext>),
    /// 建不起来、丢了、往窗口上交不了：开着的事件循环都结束以前用 CPU 画。
    Unusable,
}

fn card() -> MutexGuard<'static, Card> {
    CARD.lock().expect("拿着锁时不会崩")
}

impl Gpu {
    pub(crate) fn new() -> Self {
        let forced = match std::env::var("TONDO_RENDERER").as_deref() {
            Ok("gpu") => Some(Rendering::Gpu),
            Ok("cpu") => Some(Rendering::Cpu),
            Ok("auto") => Some(Rendering::Auto),
            _ => None,
        };
        card().event_loops += 1;
        Self { forced }
    }

    pub(crate) fn rendering(&self, app: &dyn Application, window: WindowId) -> Rendering {
        self.forced.unwrap_or_else(|| app.rendering(window))
    }

    /// 窗口 `window` 现在该用哪块显卡画；`None` 是用 CPU 画（应用没要，显卡还在建或者用不了）。
    pub(crate) fn wanted(
        &self,
        app: &dyn Application,
        window: WindowId,
        motion: &mut Motion,
    ) -> Option<Arc<GpuContext>> {
        let gpu = match self.rendering(app, window) {
            Rendering::Cpu => false,
            Rendering::Auto => motion.wants_gpu(Instant::now()),
            Rendering::Gpu => true,
        };
        if !gpu {
            return None;
        }
        let mut card = card();
        match &card.state {
            State::Ready(context) if context.is_lost() => card.state = State::Unusable,
            State::Ready(context) => return Some(Arc::clone(context)),
            State::Idle => card.open(),
            State::Opening(_) | State::Unusable => {}
        }
        None
    }

    /// 没有窗口用显卡画了就放开它：独显才能断电，驱动、纹理也不占着内存。窗口收掉、换了画法以后调。
    pub(crate) fn release_unused(&self) {
        let mut card = card();
        if matches!(&card.state, State::Ready(context) if Arc::strong_count(context) == 1) {
            card.state = State::Idle;
        }
    }

    /// 显卡用不了（往窗口上交不了画面）：以后都用 CPU 画。
    pub(crate) fn give_up(&mut self, why: impl Display) {
        card().give_up(why);
    }
}

impl Drop for Gpu {
    /// 平台先收窗口、再收它：到这里自己的窗口都不用显卡了。
    fn drop(&mut self) {
        let mut last = card();
        last.event_loops -= 1;
        if last.event_loops > 0 {
            return;
        }
        // 程序退出时驱动还在后台建会崩：等它建完再收。
        if let State::Opening(opening) = std::mem::replace(&mut last.state, State::Idle) {
            drop(last);
            opening.join().expect("建显卡的线程不会崩");
            last = card();
        }
        if last.event_loops == 0 {
            last.state = State::Idle;
        }
    }
}

impl Card {
    fn open(&mut self) {
        let opening = std::thread::Builder::new()
            .name("tondo-gpu-open".to_owned())
            .spawn(|| {
                let power = wgpu::PowerPreference::from_env()
                    .unwrap_or(wgpu::PowerPreference::HighPerformance);
                let opened = GpuContext::new(power);
                let mut card = card();
                match opened {
                    Ok(context) => card.state = State::Ready(context),
                    Err(error) => card.give_up(error),
                }
            });
        match opening {
            Ok(opening) => self.state = State::Opening(opening),
            Err(error) => self.give_up(error),
        }
    }

    fn give_up(&mut self, why: impl Display) {
        eprintln!("用显卡画不了，改用 CPU 画：{why}");
        self.state = State::Unusable;
    }
}
