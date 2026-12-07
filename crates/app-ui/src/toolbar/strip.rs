//! 一条工具栏的控件：量各项的自然宽度，按 `strip_arrange` 排，给每组按钮画底槽，收不下的
//! 按钮收进末尾的「»」。
//!
//! 为什么自己写而不用 `Row`：放不下时要逐个按钮收进「»」，而按钮组的底槽要跟着还露着的按钮
//! 缩；文字项、带名字的动作按钮多宽也只有排版时量得出。「»」按钮由这里自己画、自己接按下，
//! 因为收了哪些项只有这次排版知道，按下时随消息带出去。
//!
//! 右键、编辑时的按下拖起、拖动中的插入位置也都在这里接：它们要的是各项此刻的位置，控件
//! 拿着自己的排版最直接，不往状态里回传坐标。

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Quad};
use iced::advanced::widget::{self, tree, Tree, Widget};
use iced::advanced::{overlay, Clipboard, Shell};
use iced::widget::{button, container};
use std::time::Instant;

use iced::{mouse, window, Color, Element, Event, Length, Point, Rectangle, Size, Theme, Vector};

use bennu_theme::icons::{themed_icon, IconSymbol, IconTone};

use super::strip_arrange::{arrange, Arrangement, SlotKind, Span, StripMetrics};
use super::strip_editing::{editing_frame, hovered_item_tint, Slides, StripEditing, DROP_REACH};
use super::ToolbarBar;
use crate::app::toolbar::ToolbarMessage;
use crate::app::toolbar_editing::{ToolbarDragOrigin, ToolbarDropTarget, ToolbarEditingMessage};
use crate::model::Message;

/// 一条栏的样子（上下两条不同）。
pub(crate) struct StripLook {
    pub(crate) metrics: StripMetrics,
    /// 一行的高度，也是一组按钮连底槽的高度。没有按钮的行（只有输入框、文字、编辑时加第二行
    /// 的空行）也至少这么高：编辑时描的框按这一行的高度画，各行一样。
    pub(crate) run_height: f32,
    /// 一组按钮的底槽；没有底槽的栏是 `None`。
    pub(crate) track: Option<fn(&Theme) -> container::Style>,
    pub(crate) overflow_button: fn(&Theme, button::Status) -> button::Style,
    pub(crate) overflow_height: f32,
    pub(crate) overflow_icon_size: f32,
    /// 编辑时描的框比这条栏的各项四边各多出多少（负数是往里收）：框要匀称地落在栏里，
    /// 各栏外面留的空不一样，由栏自己给。
    pub(crate) frame_outset: iced::Padding,
}

pub(crate) struct ToolbarStrip<'a> {
    bar: ToolbarBar,
    look: StripLook,
    kinds: Vec<SlotKind>,
    /// 每格对应布局里第几项；临时展开的输入框不在布局里，是 `None`。
    items: Vec<Option<usize>>,
    /// 各格的元素，最后多一个「»」的图标。
    children: Vec<Element<'a, Message>>,
    editing: Option<StripEditing>,
}

impl<'a> ToolbarStrip<'a> {
    pub(crate) fn new(bar: ToolbarBar, look: StripLook) -> Self {
        Self {
            bar,
            look,
            kinds: Vec::new(),
            items: Vec::new(),
            children: Vec::new(),
            editing: None,
        }
    }

    /// 在编辑工具栏：各项不响应自己的按下，按下就是拖起来。
    pub(crate) fn editing(&mut self, editing: StripEditing) {
        self.editing = Some(editing);
    }

    pub(crate) fn push(
        &mut self,
        kind: SlotKind,
        item: Option<usize>,
        element: impl Into<Element<'a, Message>>,
    ) {
        self.kinds.push(kind);
        self.items.push(item);
        self.children.push(element.into());
    }

    fn slot_count(&self) -> usize {
        self.kinds.len()
    }
}

impl<'a> From<ToolbarStrip<'a>> for Element<'a, Message> {
    fn from(mut strip: ToolbarStrip<'a>) -> Self {
        let icon_size = strip.look.overflow_icon_size;
        strip
            .children
            .push(themed_icon(IconSymbol::ChevronsRight, IconTone::Normal, icon_size).into());
        Element::new(strip)
    }
}

#[derive(Default)]
struct StripState {
    arrangement: Option<Arrangement>,
    /// 被裁窄的文字项：画的时候要裁到自己的格子里。
    clipped: Vec<bool>,
    overflow_hovered: bool,
    /// 编辑时各项滑到新位置。
    slides: Slides,
    /// 编辑时指针下的那一项（布局下标）。
    hovered_item: Option<usize>,
    /// 拖动中这条栏上一次报出去的插入位置：变了才报，离开时报一次离开。
    reported_target: Option<usize>,
    /// 上次排版时的布局修改次数。
    revision: u64,
}

impl StripState {
    /// 露着、在布局里的各项：(第几格, 布局下标)。
    fn placed_items<'s>(
        &'s self,
        items: &'s [Option<usize>],
    ) -> impl Iterator<Item = (usize, usize)> + 's {
        let slots = self
            .arrangement
            .as_ref()
            .map_or(&[][..], |arrangement| &arrangement.slots[..]);
        slots
            .iter()
            .zip(items)
            .enumerate()
            .filter_map(|(slot, (span, item))| span.and(*item).map(|item| (slot, item)))
    }

    fn overflow_bounds(&self, bounds: Rectangle, look: &StripLook) -> Option<Rectangle> {
        let span = self.arrangement.as_ref()?.overflow?;
        Some(centered(bounds, span, look.overflow_height))
    }
}

/// 在整条的高度里竖直居中的一段。
fn centered(bounds: Rectangle, span: Span, height: f32) -> Rectangle {
    Rectangle {
        x: bounds.x + span.x,
        y: bounds.y + (bounds.height - height) / 2.0,
        width: span.width,
        height,
    }
}

impl Widget<Message, Theme, iced::Renderer> for ToolbarStrip<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<StripState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(StripState::default())
    }

    fn children(&self) -> Vec<Tree> {
        self.children.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.children);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let available = limits.max().width;
        let max_height = limits.max().height;
        let count = self.slot_count();
        let measure = layout::Limits::new(Size::ZERO, Size::new(available, max_height));

        let natural: Vec<f32> = (0..count)
            .map(|index| match self.kinds[index] {
                SlotKind::Field { .. } | SlotKind::Flex { .. } | SlotKind::Break => 0.0,
                SlotKind::Button | SlotKind::Fixed | SlotKind::Text => {
                    self.children[index]
                        .as_widget_mut()
                        .layout(&mut tree.children[index], renderer, &measure)
                        .size()
                        .width
                }
            })
            .collect();
        let arrangement = arrange(&self.kinds, &natural, available, &self.look.metrics);

        // 不按里面有没有按钮定：只有一句提示的空行按提示的字高排，编辑框就扁成一条、字露在框
        // 外面（2026-12-07 底部条下面那条加第二行的空行）。
        let mut height = self.look.run_height;
        // 收进「»」的项也照它自己的排法排一遍（压成零大小）：节点的层级必须是它自己给的，
        // 遍历控件树的操作（查焦点）会按它的子节点往下走。
        let hidden = layout::Limits::new(Size::ZERO, Size::ZERO);
        let mut nodes: Vec<layout::Node> = (0..count)
            .map(|index| {
                let limits = match arrangement.slots[index] {
                    None => hidden,
                    Some(span) => layout::Limits::new(
                        Size::new(span.width, 0.0),
                        Size::new(span.width, max_height),
                    ),
                };
                let node = self.children[index].as_widget_mut().layout(
                    &mut tree.children[index],
                    renderer,
                    &limits,
                );
                if arrangement.slots[index].is_some() {
                    height = height.max(node.size().height);
                }
                node
            })
            .collect();
        let overflow_node = self.children[count].as_widget_mut().layout(
            &mut tree.children[count],
            renderer,
            if arrangement.overflow.is_some() {
                &measure
            } else {
                &hidden
            },
        );
        if arrangement.overflow.is_some() {
            height = height.max(self.look.overflow_height);
        }

        for (node, slot) in nodes.iter_mut().zip(&arrangement.slots) {
            if let Some(span) = slot {
                let top = (height - node.size().height) / 2.0;
                node.move_to_mut(Point::new(span.x, top));
            }
        }
        let overflow_node = match arrangement.overflow {
            Some(span) => {
                let size = overflow_node.size();
                overflow_node.move_to(Point::new(
                    span.x + (span.width - size.width) / 2.0,
                    (height - size.height) / 2.0,
                ))
            }
            None => overflow_node,
        };
        nodes.push(overflow_node);

        let state = tree.state.downcast_mut::<StripState>();
        state.clipped = (0..count)
            .map(|index| {
                self.kinds[index] == SlotKind::Text
                    && arrangement.slots[index].is_some_and(|span| span.width < natural[index])
            })
            .collect();
        state.arrangement = Some(arrangement);
        if let Some(editing) = self.editing {
            // 布局刚改过（放下、移除、恢复默认）：下标换了主人，从上次的位置滑过来是错的。
            if state.revision != editing.revision {
                state.slides.forget();
                state.revision = editing.revision;
            }
            let placed: Vec<(usize, f32)> = state
                .placed_items(&self.items)
                .map(|(slot, item)| (item, nodes[slot].bounds().x))
                .collect();
            state.slides.settle(placed, Instant::now());
        } else {
            state.slides.forget();
        }
        layout::Node::with_children(Size::new(available, height), nodes)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn widget::Operation,
    ) {
        // 收进「»」的项不在界面上，和事件、绘制一样不让操作找到它们。
        let visible = visible_slots(tree);
        operation.container(None, layout.bounds());
        operation.traverse(&mut |operation| {
            for (((child, state), layout), shown) in self
                .children
                .iter_mut()
                .zip(&mut tree.children)
                .zip(layout.children())
                .zip(visible.iter().copied())
            {
                if shown {
                    child
                        .as_widget_mut()
                        .operate(state, layout, renderer, operation);
                }
            }
        });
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
        if let Some(editing) = self.editing {
            self.update_while_editing(tree, editing, event, layout, cursor, shell);
            return;
        }
        let state = tree.state.downcast_mut::<StripState>();
        if let Some(overflow) = state.overflow_bounds(layout.bounds(), &self.look) {
            match event {
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
                    if cursor.is_over(overflow) =>
                {
                    let hidden = state
                        .arrangement
                        .as_ref()
                        .map(|arrangement| {
                            arrangement
                                .hidden
                                .iter()
                                .filter_map(|&slot| self.items[slot])
                                .collect()
                        })
                        .unwrap_or_default();
                    shell.publish(Message::Toolbar(ToolbarMessage::OverflowOpened {
                        bar: self.bar,
                        items: hidden,
                        anchor: overflow,
                    }));
                    shell.capture_event();
                    return;
                }
                Event::Mouse(mouse::Event::CursorMoved { .. } | mouse::Event::CursorLeft) => {
                    let hovered = cursor.is_over(overflow);
                    if hovered != state.overflow_hovered {
                        state.overflow_hovered = hovered;
                        shell.request_redraw();
                    }
                }
                _ => {}
            }
        }

        let visible = visible_slots(tree);
        for (((child, state), layout), shown) in self
            .children
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
            .zip(visible)
        {
            if shown {
                child.as_widget_mut().update(
                    state, event, layout, cursor, renderer, clipboard, shell, viewport,
                );
            }
        }

        // 右键：项自己没接（地址栏、搜索框也不接右键）就开工具栏的菜单。
        if matches!(
            event,
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right))
        ) && !shell.is_event_captured()
        {
            if let Some(position) = cursor.position_over(layout.bounds()) {
                shell.publish(Message::Toolbar(ToolbarMessage::ContextMenuRequested {
                    position,
                }));
                shell.capture_event();
            }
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
        let state = tree.state.downcast_ref::<StripState>();
        if let Some(editing) = self.editing {
            let over_item = cursor
                .position()
                .and_then(|position| item_at(state, &self.items, layout, position))
                .is_some();
            return match (editing.dragging, over_item) {
                (true, _) => mouse::Interaction::Grabbing,
                (false, true) => mouse::Interaction::Grab,
                (false, false) => mouse::Interaction::None,
            };
        }
        if state
            .overflow_bounds(layout.bounds(), &self.look)
            .is_some_and(|overflow| cursor.is_over(overflow))
        {
            return mouse::Interaction::Pointer;
        }
        self.children
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
            .zip(visible_slots(tree))
            .filter(|(_, shown)| *shown)
            .map(|(((child, state), layout), _)| {
                child
                    .as_widget()
                    .mouse_interaction(state, layout, cursor, viewport, renderer)
            })
            .max()
            .unwrap_or_default()
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let state_ref = tree.state.downcast_ref::<StripState>();
        let state = state_ref;
        let Some(arrangement) = &state.arrangement else {
            return;
        };
        let bounds = layout.bounds();
        let now = Instant::now();
        // 编辑时各项按滑动的偏移画；平时偏移都是 0。
        let offset_of_slot = |slot: usize| {
            self.items
                .get(slot)
                .copied()
                .flatten()
                .filter(|_| self.editing.is_some())
                .map_or(0.0, |item| state.slides.offset(item, now))
        };

        if self.editing.is_some() {
            let (background, border) = editing_frame(theme);
            fill(
                renderer,
                bounds.expand(self.look.frame_outset),
                border,
                iced::Shadow::default(),
                Some(background),
            );
        }
        if let Some(track) = self.look.track {
            let track = track(theme);
            let inset = self.look.metrics.run_inset;
            for (run, buttons) in arrangement.runs.iter().zip(&arrangement.run_buttons) {
                // 底槽围住组里头尾两个按钮此刻画在的地方：编辑时按钮各自滑，底槽跟着它们走。
                let shown = buttons
                    .and_then(|(first, last)| {
                        let first_span = arrangement.slots.get(first).copied().flatten()?;
                        let last_span = arrangement.slots.get(last).copied().flatten()?;
                        let left = first_span.x + offset_of_slot(first) - inset;
                        let right = last_span.end() + offset_of_slot(last) + inset;
                        Some(Span {
                            x: left,
                            width: (right - left).max(0.0),
                        })
                    })
                    .unwrap_or(*run);
                fill(
                    renderer,
                    centered(bounds, shown, self.look.run_height),
                    track.border,
                    track.shadow,
                    track.background,
                );
            }
        }
        if let Some(hovered) = state.hovered_item.filter(|_| self.editing.is_some()) {
            if let Some((slot, _)) = state
                .placed_items(&self.items)
                .find(|(_, item)| *item == hovered)
            {
                let cell = layout.children().nth(slot).map(|cell| cell.bounds());
                if let Some(cell) = cell {
                    fill(
                        renderer,
                        cell.expand(2.0) + Vector::new(offset_of_slot(slot), 0.0),
                        iced::Border {
                            radius: 6.0.into(),
                            ..iced::Border::default()
                        },
                        iced::Shadow::default(),
                        Some(hovered_item_tint(theme)),
                    );
                }
            }
        }
        if let Some(overflow) = state.overflow_bounds(bounds, &self.look) {
            let status = if cursor.is_over(overflow) {
                button::Status::Hovered
            } else {
                button::Status::Active
            };
            let look = (self.look.overflow_button)(theme, status);
            fill(
                renderer,
                overflow,
                look.border,
                look.shadow,
                look.background,
            );
        }

        let count = self.slot_count();
        for (index, ((child, state), layout)) in self
            .children
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
            .enumerate()
        {
            let shown = match arrangement.slots.get(index) {
                Some(slot) => slot.is_some(),
                None => index == count && arrangement.overflow.is_some(),
            };
            if !shown {
                continue;
            }
            // 编辑时各项不响应指针，也不画悬停的样子。
            let cursor = if self.editing.is_some() {
                mouse::Cursor::Unavailable
            } else {
                cursor
            };
            let offset = if index < count {
                offset_of_slot(index)
            } else {
                0.0
            };
            let draw = |renderer: &mut iced::Renderer| {
                child
                    .as_widget()
                    .draw(state, renderer, theme, style, layout, cursor, viewport);
            };
            let draw_moved = |renderer: &mut iced::Renderer| {
                if offset == 0.0 {
                    draw(renderer);
                } else {
                    iced::advanced::Renderer::with_translation(
                        renderer,
                        Vector::new(offset, 0.0),
                        draw,
                    );
                }
            };
            if state_clipped(tree, index) {
                iced::advanced::Renderer::with_layer(renderer, layout.bounds(), draw_moved);
            } else {
                draw_moved(renderer);
            }
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        // 编辑时各项不出悬停提示。收进「»」的子元素收不到事件，悬停提示停在出现的那一刻，
        // 也不能让它画出来。
        if self.editing.is_some() {
            return None;
        }
        let visible = visible_slots(tree);
        let overlays = self
            .children
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
            .zip(visible)
            .filter(|(_, shown)| *shown)
            .filter_map(|(((child, state), layout), _)| {
                child
                    .as_widget_mut()
                    .overlay(state, layout, renderer, viewport, translation)
            })
            .collect::<Vec<_>>();
        (!overlays.is_empty()).then(|| overlay::Group::with_children(overlays).overlay())
    }
}

impl ToolbarStrip<'_> {
    /// 编辑时：按下就拖起那一项，右键报给应用（动作、设备换图标）；拖动中按指针报插入位置；
    /// 各项还在滑时接着要帧。子元素一律收不到事件（按钮不按下、输入框不聚焦）。
    fn update_while_editing(
        &self,
        tree: &mut Tree,
        editing: StripEditing,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        shell: &mut Shell<'_, Message>,
    ) {
        let state = tree.state.downcast_mut::<StripState>();
        let bounds = layout.bounds();
        match event {
            Event::Window(window::Event::RedrawRequested(now)) => {
                if state.slides.moving(*now) {
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let Some(position) = cursor.position() else {
                    return;
                };
                if let Some(index) = item_at(state, &self.items, layout, position) {
                    shell.publish(editing_message(ToolbarEditingMessage::DragStarted(
                        ToolbarDragOrigin::Bar {
                            bar: self.bar,
                            index,
                        },
                    )));
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) => {
                let Some(position) = cursor.position() else {
                    return;
                };
                if let Some(index) = item_at(state, &self.items, layout, position) {
                    shell.publish(editing_message(
                        ToolbarEditingMessage::IconChoiceRequested {
                            bar: self.bar,
                            index,
                        },
                    ));
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                let hovered =
                    item_at(state, &self.items, layout, *position).filter(|_| !editing.dragging);
                if hovered != state.hovered_item {
                    state.hovered_item = hovered;
                    shell.request_redraw();
                }
                if !editing.dragging {
                    state.reported_target = None;
                    return;
                }
                let reach = Rectangle {
                    y: bounds.y - DROP_REACH,
                    height: bounds.height + 2.0 * DROP_REACH,
                    ..bounds
                };
                let target = reach.contains(*position).then(|| {
                    let centers = state.placed_items(&self.items).filter_map(|(slot, item)| {
                        let cell = layout.children().nth(slot)?.bounds();
                        Some((item, cell.center_x()))
                    });
                    editing.drop_index(centers, position.x)
                });
                if target == state.reported_target {
                    return;
                }
                state.reported_target = target;
                shell.publish(editing_message(match target {
                    Some(index) => ToolbarEditingMessage::DropTargetMoved(ToolbarDropTarget {
                        bar: self.bar,
                        strip: editing.strip,
                        row: editing.row,
                        index,
                    }),
                    None => ToolbarEditingMessage::DropTargetLeft {
                        bar: self.bar,
                        strip: editing.strip,
                    },
                }));
            }
            Event::Mouse(mouse::Event::CursorLeft) if state.hovered_item.take().is_some() => {
                shell.request_redraw();
            }
            _ => {}
        }
    }
}

fn editing_message(message: ToolbarEditingMessage) -> Message {
    Message::Toolbar(ToolbarMessage::Editing(message))
}

/// 指针下露着的那一项（布局下标）；空白处、「»」、临时展开的输入框是 `None`。
fn item_at(
    state: &StripState,
    items: &[Option<usize>],
    layout: Layout<'_>,
    position: Point,
) -> Option<usize> {
    state.placed_items(items).find_map(|(slot, item)| {
        layout
            .children()
            .nth(slot)
            .filter(|cell| cell.bounds().contains(position))
            .map(|_| item)
    })
}

/// 每个子元素这次露不露出来（收进「»」的不露；「»」图标只在有收起的项时露）。
fn visible_slots(tree: &Tree) -> Vec<bool> {
    let state = tree.state.downcast_ref::<StripState>();
    let Some(arrangement) = &state.arrangement else {
        return Vec::new();
    };
    arrangement
        .slots
        .iter()
        .map(Option::is_some)
        .chain([arrangement.overflow.is_some()])
        .collect()
}

fn state_clipped(tree: &Tree, index: usize) -> bool {
    tree.state
        .downcast_ref::<StripState>()
        .clipped
        .get(index)
        .copied()
        .unwrap_or(false)
}

fn fill(
    renderer: &mut iced::Renderer,
    bounds: Rectangle,
    border: iced::Border,
    shadow: iced::Shadow,
    background: Option<iced::Background>,
) {
    use iced::advanced::Renderer as _;
    renderer.fill_quad(
        Quad {
            bounds,
            border,
            shadow,
            snap: true,
        },
        background.unwrap_or(iced::Background::Color(Color::TRANSPARENT)),
    );
}

#[cfg(test)]
#[path = "strip_tests.rs"]
mod tests;
