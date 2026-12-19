use iced::advanced::layout::Limits;
use iced::advanced::{clipboard, Layout};
use iced::widget::slider;

use super::*;
use crate::video_preview::{StoryboardSheet, VideoStoryboard};

/// 200 宽的进度条，0 到 100 秒。
struct Probe {
    scrub: Element<'static, PreviewMessage, Theme, ()>,
    tree: Tree,
    node: layout::Node,
}

impl Probe {
    fn new(pictures: Option<StoryboardPictures>) -> Self {
        let bar = slider(0.0..=100.0, 0.0, PreviewMessage::VideoPreviewSeekRequested).width(200.0);
        let mut scrub = scrub_preview(
            bar,
            Some(ScrubPreview {
                duration: Duration::from_secs(100),
                pictures,
            }),
        );
        let mut tree = Tree::new(&scrub);
        let node = scrub.as_widget_mut().layout(
            &mut tree,
            &(),
            &Limits::new(Size::ZERO, Size::new(200.0, 40.0)),
        );
        Self { scrub, tree, node }
    }

    fn middle_y(&self) -> f32 {
        self.node.bounds().center_y()
    }

    fn deliver(&mut self, event: Event, at: Point) -> Vec<PreviewMessage> {
        let viewport = Rectangle::with_size(Size::new(400.0, 400.0));
        let mut messages = Vec::new();
        let mut shell = Shell::new(&mut messages);
        self.scrub.as_widget_mut().update(
            &mut self.tree,
            &event,
            Layout::new(&self.node),
            mouse::Cursor::Available(at),
            &(),
            &mut clipboard::Null,
            &mut shell,
            &viewport,
        );
        messages
    }

    fn moved(&mut self, x: f32, y: f32) -> Vec<PreviewMessage> {
        let at = Point::new(x, y);
        self.deliver(Event::Mouse(mouse::Event::CursorMoved { position: at }), at)
    }

    fn shows_bubble(&mut self) -> bool {
        let viewport = Rectangle::with_size(Size::new(400.0, 400.0));
        self.scrub
            .as_widget_mut()
            .overlay(
                &mut self.tree,
                Layout::new(&self.node),
                &(),
                &viewport,
                Vector::ZERO,
            )
            .is_some()
    }
}

fn wants_pictures(messages: &[PreviewMessage]) -> usize {
    messages
        .iter()
        .filter(|message| matches!(message, PreviewMessage::VideoStoryboardWanted))
        .count()
}

#[test]
fn hovering_asks_for_pictures_on_entry_and_moving_sends_nothing() {
    let mut probe = Probe::new(None);
    let y = probe.middle_y();
    assert!(!probe.shows_bubble());

    assert_eq!(wants_pictures(&probe.moved(50.0, y)), 1);
    assert!(probe.shows_bubble());
    // 在上面移动：一条消息都不发（只请求重画）。
    for x in [60.0, 70.0, 150.0] {
        assert!(probe.moved(x, y).is_empty());
    }

    // 移开就收起；再进来再要一次（引擎做过的不再做）。
    assert!(probe.moved(50.0, y + 100.0).is_empty());
    assert!(!probe.shows_bubble());
    assert_eq!(wants_pictures(&probe.moved(50.0, y)), 1);
}

#[test]
fn nothing_is_asked_once_pictures_are_coming() {
    let sheet = StoryboardSheet::for_duration(Duration::from_secs(100)).expect("sheet");
    let (_, work) = crate::task::Task::<()>::none().abortable();
    let storyboard = VideoStoryboard::new(sheet, Size::new(160.0, 90.0), work);
    let mut probe = Probe::new(Some(storyboard.pictures().clone()));
    let y = probe.middle_y();

    assert!(probe.moved(50.0, y).is_empty());
    assert!(probe.shows_bubble());
}

#[test]
fn while_dragging_the_bubble_follows_past_the_bar() {
    let mut probe = Probe::new(None);
    let y = probe.middle_y();
    drop(probe.moved(100.0, y));
    drop(probe.deliver(
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        Point::new(100.0, y),
    ));
    drop(probe.moved(300.0, y + 60.0));
    assert!(probe.shows_bubble());

    drop(probe.deliver(
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
        Point::new(300.0, y + 60.0),
    ));
    drop(probe.moved(301.0, y + 60.0));
    assert!(!probe.shows_bubble());
}

#[test]
fn the_pointer_maps_onto_the_bar_like_the_slider() {
    let bar = Rectangle::new(Point::new(100.0, 10.0), Size::new(200.0, 16.0));
    let at = |x: f32, y: f32| mouse::Cursor::Available(Point::new(x, y));
    assert_eq!(pointer_share(at(150.0, 18.0), bar, false), Some(0.25));
    assert_eq!(pointer_share(at(150.0, 60.0), bar, false), None);
    // 拖动中移出两头：夹在 0 和 1。
    assert_eq!(pointer_share(at(40.0, 60.0), bar, true), Some(0.0));
    assert_eq!(pointer_share(at(900.0, 60.0), bar, true), Some(1.0));
    assert_eq!(pointer_share(mouse::Cursor::Unavailable, bar, true), None);
}

#[test]
fn the_bubble_stays_inside_the_window() {
    let window = Rectangle::with_size(Size::new(400.0, 300.0));
    let size = Size::new(168.0, 114.0);
    // 中间：居中在指针正上方。
    let middle = bubble_origin(Point::new(200.0, 250.0), size, window);
    assert_eq!(middle, Point::new(116.0, 250.0 - BUBBLE_GAP - 114.0));
    // 靠左、靠右：贴着窗口边留一点。
    assert_eq!(
        bubble_origin(Point::new(5.0, 250.0), size, window).x,
        WINDOW_MARGIN
    );
    assert_eq!(
        bubble_origin(Point::new(395.0, 250.0), size, window).x,
        400.0 - WINDOW_MARGIN - 168.0
    );
    // 上面放不下：贴着窗口上沿。
    assert_eq!(
        bubble_origin(Point::new(200.0, 40.0), size, window).y,
        WINDOW_MARGIN
    );
}
