//! 到了应用要的时刻把事件循环叫醒，去画那个窗口。两个后端一样。

use std::time::Instant;

use calloop::timer::{TimeoutAction, Timer};
use calloop::{LoopHandle, RegistrationToken};

/// 挂着的定时器和它几点响；响过以后没有。
pub(crate) type Armed = Option<(Instant, RegistrationToken)>;

/// 让事件循环在 `wanted` 叫 `ring`；时刻变了就换掉原来的定时器。
///
/// 响过、还没画的（`woken`）不再挂，画了才接着算。窗口被挡住、在别的工作区时合成器不让画，应用要的时刻一直是
/// 过去的那个：挂上就响，事件循环停不下来，占满一个核。
pub(crate) fn sync<Client: 'static>(
    event_loop: &LoopHandle<'static, Client>,
    armed: &mut Armed,
    woken: bool,
    wanted: Option<Instant>,
    mut ring: impl FnMut(&mut Client) + 'static,
) {
    if armed.as_ref().map(|(at, _)| *at) == wanted {
        return;
    }
    if let Some((_, token)) = armed.take() {
        event_loop.remove(token);
    }
    let Some(at) = wanted.filter(|_| !woken) else {
        return;
    };
    let token = event_loop
        .insert_source(Timer::from_deadline(at), move |_, _, client| {
            ring(client);
            TimeoutAction::Drop
        })
        .expect("定时器只排进事件循环自己的表里，不会失败");
    *armed = Some((at, token));
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use calloop::EventLoop;

    use super::*;

    #[derive(Default)]
    struct Window {
        armed: Armed,
        woken: bool,
        rings: usize,
    }

    /// 窗口被挡住、在别的工作区时合成器不让画：到点了记着就行，不能一直响、占满一个核。能画了再画，之后
    /// 照样叫得醒。
    #[test]
    fn a_window_that_cannot_draw_yet_is_woken_only_once() {
        let mut event_loop = EventLoop::<Window>::try_new().unwrap();
        let handle = event_loop.handle();
        let mut window = Window::default();
        let mut turn = |window: &mut Window| {
            let due = Some(Instant::now() - Duration::from_secs(1));
            sync(&handle, &mut window.armed, window.woken, due, |window| {
                window.armed = None;
                window.woken = true;
                window.rings += 1;
            });
            event_loop.dispatch(Duration::ZERO, window).unwrap();
        };

        for _ in 0..20 {
            turn(&mut window);
        }
        assert_eq!((window.rings, window.woken), (1, true));

        window.woken = false;
        turn(&mut window);
        assert_eq!(window.rings, 2);
    }
}
