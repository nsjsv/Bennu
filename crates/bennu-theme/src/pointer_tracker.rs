use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use crate::pointer_motion::PointerMotion;
use iced::advanced::widget::tree;
use iced::advanced::{layout, overlay, renderer, widget, Clipboard, Layout, Shell, Widget};
use iced::{mouse, Element, Event, Length, Point, Rectangle, Size, Vector};

/// 指针最后所在的位置（窗口坐标），由窗口根部的 [`track_pointer`] 静默写入。
///
/// 位置是输入状态，不是应用状态：大多数时候只在按下、悬停重算时读一次。若每次
/// 移动都发消息，iced 每条消息都要重建所有窗口的界面并重画（高回报率鼠标每秒
/// 三百多次），所以只写这里，不打扰 update。
#[derive(Debug, Clone, Default)]
pub struct PointerPosition {
    position: Rc<Cell<Option<Point>>>,
    /// 最后一次真移动的时刻（全屏控件「停多久才藏」读它）。
    motion: PointerMotion,
}

impl PointerPosition {
    pub fn get(&self) -> Option<Point> {
        self.position.get()
    }

    pub fn set(&self, position: Option<Point>) {
        self.position.set(position);
    }

    pub fn motion(&self) -> PointerMotion {
        self.motion.clone()
    }
}

/// 窗口里的指针移动怎样作为消息发出去。
pub enum PointerFollow<'a, Message> {
    /// 没有东西跟着指针走：只记位置和时刻。
    Still,
    /// 拖动、改大小、框选，全屏时把藏着的控件叫出来：每帧最多发一次最新的位置（见 [`HeldMove`]）。
    Moves(Box<dyn Fn(Point) -> Message + 'a>),
    /// 第一次移动、以及进出这一条（窗口坐标的纵向范围）时才发：底部控制条移到这里才出现。
    Band {
        top: f32,
        bottom: f32,
        on_move: Box<dyn Fn(Point) -> Message + 'a>,
    },
}

/// 跟着指针走时还没发出去的最新位置：每帧最多发一次。
///
/// 高回报率鼠标每秒上千次移动，而 iced 每条消息都要重建所有窗口的界面，逐次发会让主线程
/// 跟不上、越拖越卡；屏幕一帧只画一次，中间的位置没人看得见。下一帧的重画、或者先到的
/// 按下、松开、按键，都先把攒着的位置发出去，拖动的终点和先后不变。
#[derive(Debug, Default)]
pub struct HeldMove(Option<Point>);

impl HeldMove {
    /// 换成最新的位置，并要下一帧来把它发出去。
    pub fn hold<Message>(&mut self, position: Point, shell: &mut Shell<'_, Message>) {
        self.0 = Some(position);
        shell.request_redraw();
    }

    pub fn take(&mut self) -> Option<Point> {
        self.0.take()
    }

    /// 处理 `event` 之前该发出去的位置：移动只会换掉它，别的事件都要它先走。
    pub fn due_before(&mut self, event: &Event) -> Option<Point> {
        match event {
            Event::Mouse(mouse::Event::CursorMoved { .. }) => None,
            _ => self.take(),
        }
    }
}

/// 包住一个窗口的整棵界面：记下指针位置和移动时刻，按 `follow` 决定哪些移动作为消息发出去。
pub fn track_pointer<'a, Message, Theme, Renderer>(
    content: impl Into<Element<'a, Message, Theme, Renderer>>,
    position: Option<PointerPosition>,
    follow: PointerFollow<'a, Message>,
) -> Element<'a, Message, Theme, Renderer>
where
    Message: 'a,
    Theme: 'a,
    Renderer: iced::advanced::Renderer + 'a,
{
    Element::new(PointerTracker {
        content: content.into(),
        position,
        follow,
    })
}

struct PointerTracker<'a, Message, Theme, Renderer> {
    content: Element<'a, Message, Theme, Renderer>,
    position: Option<PointerPosition>,
    follow: PointerFollow<'a, Message>,
}

#[derive(Debug, Default)]
struct TrackerState {
    /// 上次发出移动时指针在不在那一条里；不是按「一条」跟着时清掉，再按一条跟时第一次移动照发。
    in_band: Option<bool>,
    /// 按 [`PointerFollow::Moves`] 跟着时，这一帧还没发出去的最新位置。
    held_move: HeldMove,
}

impl<'a, Message, Theme, Renderer> Widget<Message, Theme, Renderer>
    for PointerTracker<'a, Message, Theme, Renderer>
where
    Renderer: iced::advanced::Renderer,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<TrackerState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(TrackerState::default())
    }

    fn children(&self) -> Vec<widget::Tree> {
        vec![widget::Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut widget::Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut widget::Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut widget::Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn widget::Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut widget::Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<TrackerState>();
        if let (Some(position), PointerFollow::Moves(on_move)) =
            (state.held_move.due_before(event), &self.follow)
        {
            shell.publish(on_move(position));
        }
        // 指针出了窗口，宿主就把底部控件藏了；从底边移回来直接落在那一条里，不算进出的话
        // 控件就一直不出来。所以出窗口就忘掉在不在那一条，回来的第一次移动照发。
        if let Event::Mouse(mouse::Event::CursorLeft) = event {
            state.in_band = None;
        }
        // 坐标取自事件本身：指针在浮层上时 iced 把 `cursor` 标成不可用，但根部照样收到移动。
        if let Event::Mouse(mouse::Event::CursorMoved { position }) = event {
            if let Some(tracked) = &self.position {
                tracked.set(Some(*position));
                tracked.motion.record(Instant::now());
            }
            match &self.follow {
                PointerFollow::Still => state.in_band = None,
                PointerFollow::Moves(_) => {
                    state.in_band = None;
                    state.held_move.hold(*position, shell);
                }
                PointerFollow::Band {
                    top,
                    bottom,
                    on_move,
                } => {
                    let in_band = (*top..=*bottom).contains(&position.y);
                    if state.in_band != Some(in_band) {
                        state.in_band = Some(in_band);
                        shell.publish(on_move(*position));
                    }
                }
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

    fn mouse_interaction(
        &self,
        tree: &widget::Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &widget::Tree,
        renderer: &mut Renderer,
        theme: &Theme,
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

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut widget::Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

#[cfg(test)]
mod tests {
    use iced::advanced::layout::Limits;
    use iced::advanced::{clipboard, widget::Tree};

    use super::*;

    fn moved(x: f32, y: f32) -> Event {
        Event::Mouse(mouse::Event::CursorMoved {
            position: Point::new(x, y),
        })
    }

    fn next_frame() -> Event {
        Event::Window(iced::window::Event::RedrawRequested(Instant::now()))
    }

    /// 让一串事件经过记录器：返回记下的位置、有没有记下时刻、发出的消息、要没要下一帧。
    fn pass_through(
        follow: PointerFollow<'static, Point>,
        events: &[Event],
    ) -> (Option<Point>, bool, Vec<Point>, bool) {
        let tracked = PointerPosition::default();
        let mut element: Element<'_, Point, (), ()> =
            track_pointer(iced::widget::Space::new(), Some(tracked.clone()), follow);
        let mut tree = Tree::new(&element);
        let node = element.as_widget_mut().layout(
            &mut tree,
            &(),
            &Limits::new(Size::ZERO, Size::new(100.0, 100.0)),
        );
        let mut messages = Vec::new();
        let mut wants_frame = false;
        for event in events {
            let mut shell = Shell::new(&mut messages);
            element.as_widget_mut().update(
                &mut tree,
                event,
                Layout::new(&node),
                mouse::Cursor::Unavailable,
                &(),
                &mut clipboard::Null,
                &mut shell,
                &Rectangle::new(Point::ORIGIN, Size::new(100.0, 100.0)),
            );
            wants_frame |= shell.redraw_request() == iced::window::RedrawRequest::NextFrame;
        }
        (
            tracked.get(),
            tracked.motion().last().is_some(),
            messages,
            wants_frame,
        )
    }

    fn follow_moves() -> PointerFollow<'static, Point> {
        PointerFollow::Moves(Box::new(|position| position))
    }

    /// 没人跟着指针走时只记位置和时刻、不发消息，也不要重画。
    #[test]
    fn movement_is_recorded_silently_while_nothing_follows_it() {
        assert_eq!(
            pass_through(PointerFollow::Still, &[moved(12.0, 24.0), next_frame()]),
            (Some(Point::new(12.0, 24.0)), true, Vec::new(), false)
        );
    }

    /// 跟着指针走时一帧里的多次移动只发一次、发的是最后的位置；位置照样每次都记。
    #[test]
    fn followed_moves_are_published_once_per_frame_with_the_latest_position() {
        let (position, _, published, wants_frame) = pass_through(
            follow_moves(),
            &[moved(1.0, 1.0), moved(2.0, 2.0), moved(3.0, 3.0)],
        );
        assert_eq!(position, Some(Point::new(3.0, 3.0)));
        assert!(published.is_empty());
        assert!(wants_frame);

        let (_, _, published, _) = pass_through(
            follow_moves(),
            &[
                moved(1.0, 1.0),
                moved(2.0, 2.0),
                next_frame(),
                next_frame(),
                moved(3.0, 3.0),
                next_frame(),
            ],
        );
        assert_eq!(published, vec![Point::new(2.0, 2.0), Point::new(3.0, 3.0)]);
    }

    /// 帧还没到就松开：攒着的位置先发，拖动的终点不丢。
    #[test]
    fn a_release_before_the_next_frame_publishes_the_last_move_first() {
        let (_, _, published, _) = pass_through(
            follow_moves(),
            &[
                moved(4.0, 5.0),
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
                next_frame(),
            ],
        );
        assert_eq!(published, vec![Point::new(4.0, 5.0)]);
    }

    /// 按一条跟着时：第一次移动发，之后只在进出那一条时发。
    #[test]
    fn a_band_publishes_the_first_move_and_crossings_only() {
        let moves = [
            Point::new(5.0, 10.0),
            Point::new(6.0, 20.0),
            Point::new(7.0, 85.0),
            Point::new(8.0, 90.0),
            Point::new(9.0, 40.0),
            Point::new(9.0, 41.0),
        ];
        let events: Vec<Event> = moves.iter().map(|point| moved(point.x, point.y)).collect();
        let (_, _, published, _) = pass_through(
            PointerFollow::Band {
                top: 80.0,
                bottom: 100.0,
                on_move: Box::new(|position| position),
            },
            &events,
        );
        assert_eq!(published, vec![moves[0], moves[2], moves[4]]);
    }

    /// 从底边出窗口再从底边回来：两次都落在那一条里，回来的那次也要发。
    #[test]
    fn a_band_publishes_again_after_the_pointer_left_the_window() {
        let (_, _, published, _) = pass_through(
            PointerFollow::Band {
                top: 80.0,
                bottom: 100.0,
                on_move: Box::new(|position| position),
            },
            &[
                moved(5.0, 95.0),
                Event::Mouse(mouse::Event::CursorLeft),
                moved(6.0, 99.0),
            ],
        );
        assert_eq!(published, vec![Point::new(5.0, 95.0), Point::new(6.0, 99.0)]);
    }
}
