//! 按住不放、正在重复的键：重复的定时器，和它是在哪个窗口里按下的。

use std::time::Duration;

use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay_client_toolkit::reexports::calloop::{LoopHandle, RegistrationToken};
use smithay_client_toolkit::seat::keyboard::KeyEvent;
use tondo::WindowId;

struct HeldKey {
    window: WindowId,
    event: KeyEvent,
    timer: RegistrationToken,
}

/// 一次最多一个键在重复。
#[derive(Default)]
pub(crate) struct KeyRepeat {
    held: Option<HeldKey>,
}

impl KeyRepeat {
    /// 窗口 `window` 里按下了 `event`：过了 `delay` 开始一次次调 `repeat`。原来在重复的键停下。
    pub(crate) fn start<D>(
        &mut self,
        handle: &LoopHandle<'static, D>,
        window: WindowId,
        event: KeyEvent,
        delay: Duration,
        mut repeat: impl FnMut(&mut D) -> TimeoutAction + 'static,
    ) {
        self.stop(handle);
        let timer =
            handle.insert_source(Timer::from_duration(delay), move |_, _, data| repeat(data));
        self.held = timer.ok().map(|timer| HeldKey {
            window,
            event,
            timer,
        });
    }

    pub(crate) fn event(&self) -> Option<&KeyEvent> {
        self.held.as_ref().map(|held| &held.event)
    }

    pub(crate) fn stop<D>(&mut self, handle: &LoopHandle<'static, D>) {
        if let Some(held) = self.held.take() {
            handle.remove(held.timer);
        }
    }

    /// 窗口 `window` 收掉了：在它里面按下的键不再重复。按下的键可以关掉自己的窗口（选择窗里的 Esc），面销毁以后
    /// 合成器说的「键盘走了」「松开了」都到不了这里，不停的话会一直重复到下一个窗口里去。
    pub(crate) fn window_closed<D>(&mut self, handle: &LoopHandle<'static, D>, window: WindowId) {
        if self.held.as_ref().is_some_and(|held| held.window == window) {
            self.stop(handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smithay_client_toolkit::reexports::calloop::EventLoop;
    use smithay_client_toolkit::seat::keyboard::Keysym;

    const PICKER: WindowId = 1;
    const OTHER: WindowId = 2;

    /// 在 `PICKER` 里按住 Esc，收掉 `closed`，之后 Esc 还重复了没有。
    fn repeats_after_closing(closed: WindowId) -> bool {
        let mut event_loop = EventLoop::<u32>::try_new().expect("建事件循环");
        let handle = event_loop.handle();
        let escape = KeyEvent {
            time: 0,
            raw_code: 1,
            keysym: Keysym::Escape,
            utf8: None,
        };
        let mut repeat = KeyRepeat::default();
        repeat.start(&handle, PICKER, escape, Duration::ZERO, |repeated| {
            *repeated += 1;
            TimeoutAction::Drop
        });
        repeat.window_closed(&handle, closed);
        let mut repeated = 0;
        event_loop
            .dispatch(Duration::from_millis(20), &mut repeated)
            .expect("跑事件循环");
        assert_eq!(repeat.event().is_some(), repeated > 0);
        repeated > 0
    }

    /// Esc 按下就关掉选择窗，松开时窗口已经没了：不能接着重复，不然下一个选择窗一开就被关掉。
    #[test]
    fn a_key_that_closed_its_window_stops_repeating() {
        assert!(!repeats_after_closing(PICKER));
    }

    #[test]
    fn closing_another_window_leaves_the_held_key_repeating() {
        assert!(repeats_after_closing(OTHER));
    }
}
