//! 自己画的标题栏：挪出一点才拖窗口，双击最大化、还原，右键弹窗口菜单；最小化、最大化、关闭按钮照窗口
//! 管理器最新给的状态要它做；状态变了告诉应用一次。

use tondo::{InputEvent, PointerButton, WindowAction, WindowRequests, WindowState};

use super::harness::Harness;
use crate::{
    column, drag_window, fill, row, space, window_button, App, Element, IconButton, WindowButton,
    WindowId, MAIN_WINDOW,
};

#[derive(Default)]
struct Titled {
    states: Vec<WindowState>,
    closed: bool,
}

impl App for Titled {
    fn view(&self, _window: WindowId) -> Element<Self> {
        column![
            drag_window(space(fill(), 40)),
            row![
                window_button(WindowButton::Minimize),
                window_button(WindowButton::Maximize),
                window_button(WindowButton::Close),
            ],
        ]
        .into()
    }

    fn close(&mut self, _window: WindowId) -> bool {
        self.closed = true;
        true
    }

    fn window_state(&mut self, _window: WindowId, state: WindowState) {
        self.states.push(state);
    }
}

fn harness() -> Harness<Titled> {
    let mut harness = Harness::new(Titled::default(), 400, 200);
    harness.settle();
    harness
}

fn press(harness: &mut Harness<Titled>, x: f64, y: f64, button: PointerButton) -> WindowRequests {
    harness.send(InputEvent::PointerMoved { x, y });
    harness.request(InputEvent::PointerPressed { x, y, button })
}

fn release(harness: &mut Harness<Titled>, x: f64, y: f64) -> WindowRequests {
    harness.request(InputEvent::PointerReleased {
        x,
        y,
        button: PointerButton::Primary,
    })
}

fn maximized(maximized: bool) -> WindowState {
    WindowState {
        maximized,
        ..WindowState::default()
    }
}

#[test]
fn the_title_bar_drags_after_a_little_move_and_double_clicks_maximize_or_restore() {
    let mut harness = harness();
    let pressed = press(&mut harness, 100.0, 20.0, PointerButton::Primary);
    assert_eq!(pressed.window, None, "按下还不拖：可能是双击的第一下");
    let nudged = harness.request(InputEvent::PointerMoved { x: 103.0, y: 21.0 });
    assert_eq!(nudged.window, None, "手抖一点不算拖");
    let moved = harness.request(InputEvent::PointerMoved { x: 112.0, y: 20.0 });
    assert_eq!(moved.window, Some(WindowAction::Move));
    release(&mut harness, 112.0, 20.0);
    harness.frames(40);

    press(&mut harness, 100.0, 20.0, PointerButton::Primary);
    release(&mut harness, 100.0, 20.0);
    let second = press(&mut harness, 100.0, 20.0, PointerButton::Primary);
    assert_eq!(second.window, Some(WindowAction::Maximize));
    release(&mut harness, 100.0, 20.0);
    harness.frames(40);

    harness.send(InputEvent::WindowState(maximized(true)));
    press(&mut harness, 100.0, 20.0, PointerButton::Primary);
    release(&mut harness, 100.0, 20.0);
    let second = press(&mut harness, 100.0, 20.0, PointerButton::Primary);
    assert_eq!(
        second.window,
        Some(WindowAction::Unmaximize),
        "最大化了双击还原"
    );
    release(&mut harness, 100.0, 20.0);

    let menu = press(&mut harness, 80.0, 30.0, PointerButton::Secondary);
    assert_eq!(
        menu.window,
        Some(WindowAction::ShowMenu { x: 80.0, y: 30.0 })
    );
    harness.send(InputEvent::WindowState(WindowState {
        has_menu: false,
        ..maximized(true)
    }));
    let menu = press(&mut harness, 80.0, 30.0, PointerButton::Secondary);
    assert_eq!(menu.window, None, "窗口管理器没有窗口菜单就不要");
}

#[test]
fn title_bar_buttons_follow_the_latest_state_and_close_through_the_app() {
    let mut harness = harness();
    let buttons = harness.runtime.bounds_of::<IconButton<Titled>>(MAIN_WINDOW);
    let click = |harness: &mut Harness<Titled>, index: usize| {
        let bounds = buttons[index];
        let (x, y) = (
            f64::from(bounds.x + bounds.width / 2),
            f64::from(bounds.y + bounds.height / 2),
        );
        press(harness, x, y, PointerButton::Primary);
        let requests = release(harness, x, y);
        harness.settle();
        requests.window
    };
    assert_eq!(click(&mut harness, 0), Some(WindowAction::Minimize));
    assert_eq!(click(&mut harness, 1), Some(WindowAction::Maximize));
    harness.send(InputEvent::WindowState(maximized(true)));
    assert_eq!(click(&mut harness, 1), Some(WindowAction::Unmaximize));
    assert!(!harness.runtime.app().closed);
    assert_eq!(click(&mut harness, 2), None);
    assert!(harness.runtime.app().closed, "关闭交给应用");
}

/// 头一次说的和默认值一样也交给应用：应用靠它知道窗口已经用着了。
#[test]
fn the_first_window_state_reaches_the_app_even_when_it_is_the_usual_one() {
    let mut harness = harness();
    harness.send(InputEvent::WindowState(WindowState::default()));
    harness.send(InputEvent::WindowState(maximized(true)));
    assert_eq!(
        harness.runtime.app().states,
        [WindowState::default(), maximized(true)]
    );
}
