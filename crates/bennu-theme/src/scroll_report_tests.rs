use iced::advanced::clipboard;
use iced::advanced::layout::Limits;
use iced::advanced::widget::operation::scrollable::{scroll_to, AbsoluteOffset};
use iced::keyboard::{key, Key, Location, Modifiers};
use iced::widget::{mouse_area, scrollable, Column, Space};
use iced::Point;
use std::cell::Cell;
use std::rc::Rc;

use super::*;

#[derive(Debug, Clone, PartialEq)]
enum Note {
    /// 在动时报告的位置。
    At(f32),
    /// 停下时报告的位置。
    Rest(f32),
    Entered(usize),
}

const ROW: f32 = 100.0;

struct Harness {
    element: Element<'static, Note, iced::Theme, ()>,
    tree: Tree,
    node: layout::Node,
    cursor: mouse::Cursor,
    next_move: Rc<Cell<Option<f32>>>,
}

/// 在下一次重画时才把滚动区挪到给的位置：和惯性、触控板滑行一样，是处理事件时挪的（算在动）。
struct MovesOnRedraw {
    content: Element<'static, Note, iced::Theme, ()>,
    next_move: Rc<Cell<Option<f32>>>,
}

impl Widget<Note, iced::Theme, ()> for MovesOnRedraw {
    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &(), limits: &layout::Limits) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &(),
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &(),
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Note>,
        viewport: &Rectangle,
    ) {
        if matches!(event, Event::Window(window::Event::RedrawRequested(_))) {
            if let Some(y) = self.next_move.take() {
                let mut step = scroll_to::<()>(
                    widget::Id::new("list"),
                    AbsoluteOffset {
                        x: None,
                        y: Some(y),
                    },
                );
                self.content.as_widget_mut().operate(
                    &mut tree.children[0],
                    layout,
                    renderer,
                    &mut step,
                );
            }
        }
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut (),
        theme: &iced::Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }
}

impl Harness {
    /// 20 行、每行 100 像素、可视 100 像素的列表；光标给了就压在可视区中间。
    fn new(quiet: Range<f32>, cursor_over_rows: bool) -> Self {
        let rows = Column::with_children((0..20).map(|index| {
            mouse_area(Space::new().width(Length::Fill).height(ROW))
                .on_enter(Note::Entered(index))
                .into()
        }));
        let next_move = Rc::new(Cell::new(None));
        let mover = Element::new(MovesOnRedraw {
            content: scrollable(rows)
                .id(widget::Id::new("list"))
                .height(ROW)
                .into(),
            next_move: Rc::clone(&next_move),
        });
        let mut element = report_scroll(mover, quiet, |position, motion| match motion {
            ScrollMotion::Moving => Note::At(position.offset.y),
            ScrollMotion::Resting => Note::Rest(position.offset.y),
        });
        let mut tree = Tree::new(&element);
        let node = element.as_widget_mut().layout(
            &mut tree,
            &(),
            &Limits::new(Size::ZERO, Size::new(100.0, ROW)),
        );
        let cursor = if cursor_over_rows {
            mouse::Cursor::Available(Point::new(50.0, 50.0))
        } else {
            mouse::Cursor::Unavailable
        };
        Self {
            element,
            tree,
            node,
            cursor,
            next_move,
        }
    }

    /// 下一帧里滚到 `y`（在动）。
    fn move_on_next_frame(&mut self, y: f32) {
        self.next_move.set(Some(y));
    }

    fn send(&mut self, event: Event) -> (Vec<Note>, window::RedrawRequest) {
        let mut notes = Vec::new();
        let mut shell = Shell::new(&mut notes);
        self.element.as_widget_mut().update(
            &mut self.tree,
            &event,
            Layout::new(&self.node),
            self.cursor,
            &(),
            &mut clipboard::Null,
            &mut shell,
            &Rectangle::new(Point::ORIGIN, Size::new(100.0, ROW)),
        );
        let redraw = shell.redraw_request();
        (notes, redraw)
    }

    fn frame(&mut self, at: Instant) -> (Vec<Note>, window::RedrawRequest) {
        self.send(Event::Window(window::Event::RedrawRequested(at)))
    }

    /// 应用在两次事件之间跳到 `y`（`scroll_to`）。
    fn jump_to(&mut self, y: f32) {
        let mut jump = scroll_to::<()>(
            widget::Id::new("list"),
            AbsoluteOffset {
                x: None,
                y: Some(y),
            },
        );
        self.element.as_widget_mut().operate(
            &mut self.tree,
            Layout::new(&self.node),
            &(),
            &mut jump,
        );
    }
}

fn key_press() -> Event {
    let key = Key::Named(key::Named::ArrowDown);
    Event::Keyboard(keyboard::Event::KeyPressed {
        modified_key: key.clone(),
        physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
        key,
        location: Location::Standard,
        modifiers: Modifiers::default(),
        text: None,
        repeat: false,
    })
}

/// 第一次见到滚动区就报告，之后位置不变什么都不发。
#[test]
fn the_first_frame_reports_and_an_unchanged_position_stays_quiet() {
    let mut harness = Harness::new(0.0..1_000.0, false);
    let start = Instant::now();
    assert_eq!(harness.frame(start).0, vec![Note::Rest(0.0)]);
    assert_eq!(
        harness.frame(start + Duration::from_millis(16)),
        (Vec::new(), window::RedrawRequest::Wait)
    );
    assert!(harness.send(key_press()).0.is_empty());
}

/// 在范围里挪动不报告，停下一段时间后报告一次。
#[test]
fn moving_within_the_quiet_range_is_reported_once_it_settles() {
    let mut harness = Harness::new(0.0..1_000.0, false);
    let start = Instant::now();
    harness.frame(start);
    harness.move_on_next_frame(40.0);
    let (notes, redraw) = harness.frame(start + Duration::from_millis(16));
    assert!(notes.is_empty());
    assert_eq!(
        redraw,
        window::RedrawRequest::At(start + Duration::from_millis(16) + SETTLE)
    );
    harness.move_on_next_frame(80.0);
    let moved = start + Duration::from_millis(32);
    assert!(harness.frame(moved).0.is_empty());
    assert!(harness.frame(moved + SETTLE / 2).0.is_empty());
    assert_eq!(harness.frame(moved + SETTLE).0, vec![Note::Rest(80.0)]);
}

/// 出了应用给的范围马上报告。
#[test]
fn leaving_the_quiet_range_is_reported_at_once() {
    let mut harness = Harness::new(0.0..50.0, false);
    let start = Instant::now();
    harness.frame(start);
    harness.move_on_next_frame(30.0);
    assert!(harness
        .frame(start + Duration::from_millis(16))
        .0
        .is_empty());
    harness.move_on_next_frame(80.0);
    assert_eq!(
        harness.frame(start + Duration::from_millis(32)).0,
        vec![Note::At(80.0)]
    );
}

/// 里面的控件发消息（滚动后光标下换了一行）时，位置排在它前面。
#[test]
fn a_message_from_inside_comes_after_the_current_position() {
    let mut harness = Harness::new(0.0..1_000.0, true);
    let start = Instant::now();
    assert_eq!(
        harness.frame(start).0,
        vec![Note::Rest(0.0), Note::Entered(0)]
    );
    harness.move_on_next_frame(ROW);
    assert_eq!(
        harness.frame(start + Duration::from_millis(16)).0,
        vec![Note::At(ROW), Note::Entered(1)]
    );
}

/// 按键前把位置补上：键盘走订阅，处理按键时应用手里的位置得是准的。
#[test]
fn a_key_press_brings_the_position_up_to_date() {
    let mut harness = Harness::new(0.0..1_000.0, false);
    let start = Instant::now();
    harness.frame(start);
    harness.move_on_next_frame(30.0);
    assert!(harness
        .frame(start + Duration::from_millis(16))
        .0
        .is_empty());
    assert_eq!(harness.send(key_press()).0, vec![Note::At(30.0)]);
}

/// 空范围：每次变化都报告（框选时应用要跟着每一帧）。
#[test]
fn an_empty_quiet_range_reports_every_change() {
    let mut harness = Harness::new(0.0..0.0, false);
    let start = Instant::now();
    harness.frame(start);
    for (frame, y) in [(1, 3.0), (2, 7.0), (3, 12.0)] {
        harness.move_on_next_frame(y);
        assert_eq!(
            harness.frame(start + Duration::from_millis(16 * frame)).0,
            vec![Note::At(y)]
        );
    }
}

/// 在动时报告过的位置，停在那儿不动了也要再报告一次「停下」：应用等它才开始做缩略图。
#[test]
fn a_moving_report_is_always_followed_by_a_resting_one() {
    let mut harness = Harness::new(0.0..50.0, false);
    let start = Instant::now();
    harness.frame(start);
    harness.move_on_next_frame(80.0);
    let moved = start + Duration::from_millis(16);
    assert_eq!(
        harness.frame(moved),
        (
            vec![Note::At(80.0)],
            window::RedrawRequest::At(moved + SETTLE)
        )
    );
    assert!(harness.frame(moved + SETTLE / 2).0.is_empty());
    assert_eq!(harness.frame(moved + SETTLE).0, vec![Note::Rest(80.0)]);
    assert_eq!(
        harness.frame(moved + SETTLE * 2),
        (Vec::new(), window::RedrawRequest::Wait)
    );
}

/// 应用在两次事件之间跳过去的（揭示选中项、进出文件夹）不是在滚：马上报告停下，不等。
#[test]
fn a_jump_between_events_is_reported_as_resting_at_once() {
    let mut harness = Harness::new(0.0..1_000.0, false);
    let start = Instant::now();
    harness.frame(start);
    harness.jump_to(500.0);
    assert_eq!(
        harness.frame(start + Duration::from_millis(16)),
        (vec![Note::Rest(500.0)], window::RedrawRequest::Wait)
    );
}
