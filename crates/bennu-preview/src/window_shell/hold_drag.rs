//! 顶栏控件长按后拖动就拖窗口。顶栏几乎被按钮、地址栏、搜索框占满，空白处不多；长按把控件
//! 也变成拖窗口的把手，又不抢它们自己的手势：
//!
//! - 控件接了按下才算（没接的按下落到下面的拖动面，按下就拖）；
//! - 按住满 [`HOLD`] 还没挪开 [`SLOP`]：指针变成抓手，之后挪开 [`SLOP`] 就拖窗口；
//! - 按够之前就挪开，是控件自己的手势（选字）；原地松开还是控件自己的点击。
//!
//! 拖窗口前先给控件补一次「指针不在」的松开：合成器接管指针后控件收不到真正的松开，不补它会
//! 一直停在按下态；指针不在，按钮也不会把这次松开当成点击。

use iced::advanced::widget::{tree, Operation, Tree};
use iced::advanced::{layout, mouse, overlay, renderer, Clipboard, Layout, Shell, Widget};
use iced::time::{Duration, Instant};
use iced::{window, Element, Event, Length, Point, Rectangle, Size, Vector};

/// 按住超过半秒才算长按：正常的点击都比它短。
const HOLD: Duration = Duration::from_millis(500);
/// 挪开 8 px 才算拖：按住时手抖不算。
const SLOP: f32 = 8.0;

/// `drag` 是 `None` 时控件正被摆放（编辑工具栏）：按住是拖起那一项，长按不拖窗口。
/// 不拖时也包着：包不包会改控件树，里面控件的状态（输入框、工具栏排布）会被重建。
pub(super) fn hold_to_drag<'a, Message: Clone + 'a>(
    content: Element<'a, Message>,
    drag: Option<Message>,
) -> Element<'a, Message> {
    Element::new(HoldToDrag { content, drag })
}

struct HoldToDrag<'a, Message> {
    content: Element<'a, Message>,
    drag: Option<Message>,
}

/// 一次按住走到哪一步。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum Hold {
    #[default]
    Idle,
    /// 控件接了按下，还没按够。
    Pressing { origin: Point, since: Instant },
    /// 按够了：挪开就拖窗口。
    Armed { origin: Point },
}

impl Hold {
    /// 指针挪到 `position`。挪开了：按够以后返回 true（该拖窗口了），按够之前作废这次长按。
    fn moved(&mut self, position: Point) -> bool {
        let origin = match *self {
            Self::Idle => return false,
            Self::Pressing { origin, .. } | Self::Armed { origin } => origin,
        };
        if origin.distance(position) <= SLOP {
            return false;
        }
        let armed = matches!(self, Self::Armed { .. });
        *self = Self::Idle;
        armed
    }

    /// 一帧到了：按够就进入待拖；还没按够返回下次该看的时刻。
    fn frame(&mut self, now: Instant) -> Option<Instant> {
        let Self::Pressing { origin, since } = *self else {
            return None;
        };
        let due = since + HOLD;
        if now < due {
            return Some(due);
        }
        *self = Self::Armed { origin };
        None
    }
}

impl<Message: Clone> Widget<Message, iced::Theme, iced::Renderer> for HoldToDrag<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Hold>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Hold::default())
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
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
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        if let (Event::Mouse(mouse::Event::CursorMoved { position }), Some(drag)) =
            (event, &self.drag)
        {
            if tree.state.downcast_mut::<Hold>().moved(*position) {
                self.content.as_widget_mut().update(
                    &mut tree.children[0],
                    &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
                    layout,
                    mouse::Cursor::Unavailable,
                    renderer,
                    clipboard,
                    shell,
                    viewport,
                );
                shell.publish(drag.clone());
                shell.capture_event();
                return;
            }
        }

        let captured_before = shell.is_event_captured();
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
        let hold = tree.state.downcast_mut::<Hold>();
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                // 控件接了这次按下才算；没接的按下落到下面的拖动面。
                let taken = self.drag.is_some() && !captured_before && shell.is_event_captured();
                *hold = match cursor.position_over(layout.bounds()).filter(|_| taken) {
                    Some(origin) => {
                        let since = Instant::now();
                        shell.request_redraw_at(since + HOLD);
                        Hold::Pressing { origin, since }
                    }
                    None => Hold::Idle,
                };
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => *hold = Hold::Idle,
            Event::Window(window::Event::RedrawRequested(now)) => {
                if let Some(due) = hold.frame(*now) {
                    shell.request_redraw_at(due);
                }
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        if let Hold::Armed { .. } = tree.state.downcast_ref::<Hold>() {
            return mouse::Interaction::Grabbing;
        }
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
        tree: &Tree,
        renderer: &mut iced::Renderer,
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

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, iced::Theme, iced::Renderer>> {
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
#[path = "hold_drag_tests.rs"]
mod tests;
