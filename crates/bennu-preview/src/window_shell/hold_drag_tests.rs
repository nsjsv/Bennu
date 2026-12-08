use iced::advanced::clipboard;
use iced::widget::{button, Space};
use iced::{Font, Pixels};
use iced_runtime::user_interface::{self, Cache, UserInterface};

use super::*;

#[test]
fn a_hold_moves_the_window_only_when_moved_after_it_is_long_enough() {
    let origin = Point::new(20.0, 20.0);
    let since = Instant::now();
    let mut hold = Hold::Pressing { origin, since };

    assert_eq!(hold.frame(since + HOLD / 2), Some(since + HOLD));
    assert!(
        !hold.moved(Point::new(24.0, 20.0)),
        "a shaky hand is not a drag"
    );
    assert_eq!(hold.frame(since + HOLD), None);
    assert_eq!(hold, Hold::Armed { origin });
    assert!(!hold.moved(Point::new(24.0, 20.0)));
    assert!(hold.moved(Point::new(40.0, 20.0)));
    assert_eq!(hold, Hold::Idle);

    // 按够之前就挪开：是控件自己的手势，之后再久也不拖窗口。
    let mut hold = Hold::Pressing { origin, since };
    assert!(!hold.moved(Point::new(40.0, 20.0)));
    assert_eq!(hold.frame(since + HOLD * 2), None);
    assert!(!hold.moved(Point::new(80.0, 20.0)));
}

#[derive(Debug, Clone, PartialEq)]
enum HoldMessage {
    Click,
    Drag,
}

const BUTTON: Point = Point::new(20.0, 20.0);

/// 左边一个按钮，右边是不接按下的空白；`events` 依次送进同一棵树，返回发出的消息和最后的指针样子。
fn send(drag: Option<HoldMessage>, events: &[Event]) -> (Vec<HoldMessage>, mouse::Interaction) {
    let content = iced::widget::row![
        button(Space::new().width(40.0).height(40.0)).on_press(HoldMessage::Click),
        Space::new().width(Length::Fill),
    ];
    let mut renderer =
        iced::Renderer::Secondary(iced_tiny_skia::Renderer::new(Font::DEFAULT, Pixels(13.0)));
    let mut ui = UserInterface::build(
        hold_to_drag(content.into(), drag),
        Size::new(300.0, 48.0),
        Cache::default(),
        &mut renderer,
    );
    let mut messages = Vec::new();
    let mut interaction = mouse::Interaction::None;
    let mut cursor = mouse::Cursor::Unavailable;
    for event in events {
        if let Event::Mouse(mouse::Event::CursorMoved { position }) = event {
            cursor = mouse::Cursor::Available(*position);
        }
        let (state, _) = ui.update(
            std::slice::from_ref(event),
            cursor,
            &mut renderer,
            &mut clipboard::Null,
            &mut messages,
        );
        if let user_interface::State::Updated {
            mouse_interaction, ..
        } = state
        {
            interaction = mouse_interaction;
        }
    }
    (messages, interaction)
}

fn moved_to(x: f32) -> Event {
    Event::Mouse(mouse::Event::CursorMoved {
        position: Point::new(x, BUTTON.y),
    })
}

fn pressed() -> Event {
    Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
}

fn released() -> Event {
    Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
}

/// 按下之后过了足够久的一帧。事件在送进去之前就造好了，按下记的时刻比这里的 now 晚，多留余量。
fn held_long_enough() -> Event {
    Event::Window(window::Event::RedrawRequested(Instant::now() + HOLD * 10))
}

#[test]
fn a_quick_click_and_a_slow_click_stay_the_controls_own() {
    let quick = send(
        Some(HoldMessage::Drag),
        &[moved_to(BUTTON.x), pressed(), released()],
    );
    assert_eq!(quick.0, [HoldMessage::Click]);

    let slow = send(
        Some(HoldMessage::Drag),
        &[
            moved_to(BUTTON.x),
            pressed(),
            held_long_enough(),
            released(),
        ],
    );
    assert_eq!(slow.0, [HoldMessage::Click]);
}

#[test]
fn holding_a_control_then_moving_drags_the_window_instead_of_clicking() {
    let armed = send(
        Some(HoldMessage::Drag),
        &[moved_to(BUTTON.x), pressed(), held_long_enough()],
    );
    assert_eq!(armed.1, mouse::Interaction::Grabbing);

    let dragged = send(
        Some(HoldMessage::Drag),
        &[
            moved_to(BUTTON.x),
            pressed(),
            held_long_enough(),
            moved_to(BUTTON.x + 30.0),
            // 合成器接管指针后其实收不到；收到了按钮也已经放下，不会再点。
            moved_to(BUTTON.x),
            released(),
        ],
    );
    assert_eq!(dragged.0, [HoldMessage::Drag]);
}

#[test]
fn no_hold_drag_on_blank_space_early_moves_or_while_arranging() {
    let blank = send(
        Some(HoldMessage::Drag),
        &[
            moved_to(200.0),
            pressed(),
            held_long_enough(),
            moved_to(260.0),
        ],
    );
    assert_eq!(blank.0, [], "blank space belongs to the drag surface below");

    let early = send(
        Some(HoldMessage::Drag),
        &[
            moved_to(BUTTON.x),
            pressed(),
            moved_to(BUTTON.x + 30.0),
            held_long_enough(),
            moved_to(BUTTON.x + 60.0),
        ],
    );
    assert_eq!(early.0, []);

    let arranging = send(
        None,
        &[
            moved_to(BUTTON.x),
            pressed(),
            held_long_enough(),
            moved_to(BUTTON.x + 30.0),
        ],
    );
    assert_eq!(arranging.0, []);
    assert_ne!(arranging.1, mouse::Interaction::Grabbing);
}
