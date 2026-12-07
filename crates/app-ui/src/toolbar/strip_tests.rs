//! 真排一遍控件：子元素、控件树、收进「»」的下标对得上。

use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::Tree;
use iced::advanced::{clipboard, Shell};
use iced::widget::Space;
use iced::{mouse, Element, Event, Font, Pixels, Point, Rectangle, Size};

use super::super::strip_arrange::SlotKind;
use super::super::{ToolbarBar, TOP_METRICS};
use super::{StripLook, ToolbarStrip};
use crate::app::toolbar::ToolbarMessage;
use crate::model::Message;

fn look() -> StripLook {
    StripLook {
        metrics: TOP_METRICS,
        run_height: 32.0,
        track: None,
        overflow_button: bennu_theme::styles::transparent_button_style(),
        overflow_height: 26.0,
        overflow_icon_size: 16.0,
        frame_outset: iced::Padding::ZERO,
    }
}

fn square() -> Element<'static, Message> {
    Space::new().width(34.0).height(26.0).into()
}

#[test]
fn toolbar_strip_hides_the_last_buttons_and_reports_them_from_the_overflow() {
    let mut strip = ToolbarStrip::new(ToolbarBar::Top, look());
    for index in 0..5 {
        strip.push(SlotKind::Button, Some(index), square());
    }
    let mut element: Element<'_, Message> = strip.into();
    let mut tree = Tree::new(&element);
    let renderer =
        iced::Renderer::Secondary(iced_tiny_skia::Renderer::new(Font::DEFAULT, Pixels(16.0)));
    // 五个按钮要 176；160 放得下三个（108）加间距和「»」那组（48）。
    let limits = layout::Limits::new(Size::ZERO, Size::new(160.0, 48.0));
    let node = element
        .as_widget_mut()
        .layout(&mut tree, &renderer, &limits);

    let children = node.children();
    assert_eq!(children.len(), 6, "五项加一个「»」");
    assert_eq!(children[3].size(), Size::ZERO);
    assert_eq!(children[4].size(), Size::ZERO);
    assert_eq!(children[2].bounds().x, 71.0);

    // 「»」那组从 116 开始，按钮在 119..153。
    let overflow = Point::new(136.0, node.size().height / 2.0);
    let mut messages = Vec::new();
    let mut shell = Shell::new(&mut messages);
    element.as_widget_mut().update(
        &mut tree,
        &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        Layout::new(&node),
        mouse::Cursor::Available(overflow),
        &renderer,
        &mut clipboard::Null,
        &mut shell,
        &Rectangle::with_size(Size::new(160.0, 48.0)),
    );
    assert!(matches!(
        messages.as_slice(),
        [Message::Toolbar(ToolbarMessage::OverflowOpened { items, .. })] if items == &[3, 4]
    ));
}

fn editing_strip(editing: super::StripEditing) -> (Element<'static, Message>, Tree, layout::Node) {
    let mut strip = ToolbarStrip::new(ToolbarBar::Top, look());
    strip.editing(editing);
    for index in 0..3 {
        strip.push(SlotKind::Button, Some(index), square());
    }
    let mut element: Element<'_, Message> = strip.into();
    let mut tree = Tree::new(&element);
    let renderer =
        iced::Renderer::Secondary(iced_tiny_skia::Renderer::new(Font::DEFAULT, Pixels(16.0)));
    let limits = layout::Limits::new(Size::ZERO, Size::new(400.0, 48.0));
    let node = element
        .as_widget_mut()
        .layout(&mut tree, &renderer, &limits);
    (element, tree, node)
}

fn send(
    element: &mut Element<'static, Message>,
    tree: &mut Tree,
    node: &layout::Node,
    event: Event,
    at: Point,
) -> Vec<Message> {
    let renderer =
        iced::Renderer::Secondary(iced_tiny_skia::Renderer::new(Font::DEFAULT, Pixels(16.0)));
    let mut messages = Vec::new();
    let mut shell = Shell::new(&mut messages);
    element.as_widget_mut().update(
        tree,
        &event,
        Layout::new(node),
        mouse::Cursor::Available(at),
        &renderer,
        &mut clipboard::Null,
        &mut shell,
        &Rectangle::with_size(Size::new(400.0, 48.0)),
    );
    messages
}

#[test]
fn toolbar_strip_lifts_the_pressed_item_while_editing() {
    let (mut element, mut tree, node) = editing_strip(super::StripEditing::default());
    // 第二个按钮在 37..71。
    let messages = send(
        &mut element,
        &mut tree,
        &node,
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        Point::new(50.0, node.size().height / 2.0),
    );
    use crate::app::toolbar_editing::{ToolbarDragOrigin, ToolbarEditingMessage};
    assert!(matches!(
        messages.as_slice(),
        [Message::Toolbar(ToolbarMessage::Editing(
            ToolbarEditingMessage::DragStarted(ToolbarDragOrigin::Bar {
                bar: ToolbarBar::Top,
                index: 1
            })
        ))]
    ));
}

/// 编辑时右键一项：报给应用（动作、设备换图标），不拖起。
#[test]
fn toolbar_strip_reports_a_right_click_on_an_item_while_editing() {
    let (mut element, mut tree, node) = editing_strip(super::StripEditing::default());
    let messages = send(
        &mut element,
        &mut tree,
        &node,
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)),
        Point::new(50.0, node.size().height / 2.0),
    );
    use crate::app::toolbar_editing::ToolbarEditingMessage;
    assert!(matches!(
        messages.as_slice(),
        [Message::Toolbar(ToolbarMessage::Editing(
            ToolbarEditingMessage::IconChoiceRequested {
                bar: ToolbarBar::Top,
                index: 1
            }
        ))]
    ));
}

#[test]
fn toolbar_strip_reports_where_a_dragged_item_would_land_and_when_it_leaves() {
    use crate::app::toolbar_editing::ToolbarEditingMessage;
    let (mut element, mut tree, node) = editing_strip(super::StripEditing {
        dragging: true,
        lifted: None,
        strip: 0,
        row: crate::toolbar::ToolbarRow::First,
        revision: 0,
    });
    let middle = node.size().height / 2.0;
    let moved = |position: Point| Event::Mouse(mouse::Event::CursorMoved { position });

    // 第一、二个按钮的中线之间（20 和 54 之间）：插在第二个前面。
    let messages = send(
        &mut element,
        &mut tree,
        &node,
        moved(Point::new(40.0, middle)),
        Point::new(40.0, middle),
    );
    assert!(matches!(
        messages.as_slice(),
        [Message::Toolbar(ToolbarMessage::Editing(ToolbarEditingMessage::DropTargetMoved(target)))]
            if target.index == 1
    ));
    // 位置没变不再报。
    let messages = send(
        &mut element,
        &mut tree,
        &node,
        moved(Point::new(42.0, middle)),
        Point::new(42.0, middle),
    );
    assert!(messages.is_empty());
    // 远离这条栏：报一次离开。
    let away = Point::new(42.0, middle + 100.0);
    let messages = send(&mut element, &mut tree, &node, moved(away), away);
    assert!(matches!(
        messages.as_slice(),
        [Message::Toolbar(ToolbarMessage::Editing(
            ToolbarEditingMessage::DropTargetLeft { strip: 0, .. }
        ))]
    ));
}

/// 程序每次按下鼠标都会遍历控件树查焦点：收进「»」、带悬停提示的按钮不能让它崩。
#[test]
fn toolbar_strip_survives_tree_operations_with_hidden_tooltip_buttons() {
    use iced::advanced::widget::operation::focusable;

    let mut strip = ToolbarStrip::new(ToolbarBar::Top, look());
    for index in 0..5 {
        strip.push(
            SlotKind::Button,
            Some(index),
            bennu_theme::controls::tooltip(
                square(),
                square(),
                iced::widget::tooltip::Position::Bottom,
            ),
        );
    }
    let mut element: Element<'_, Message> = strip.into();
    let mut tree = Tree::new(&element);
    let renderer =
        iced::Renderer::Secondary(iced_tiny_skia::Renderer::new(Font::DEFAULT, Pixels(16.0)));
    let limits = layout::Limits::new(Size::ZERO, Size::new(160.0, 48.0));
    let node = element
        .as_widget_mut()
        .layout(&mut tree, &renderer, &limits);

    // 和查焦点一样走遍整棵树；不崩就是过。
    let mut focus = focusable::focus::<()>(iced::widget::Id::new("search-input"));
    element
        .as_widget_mut()
        .operate(&mut tree, Layout::new(&node), &renderer, &mut focus);
}

/// 没有按钮的一行（编辑时加第二行的空行只有一句提示）也是一行高：编辑框按这一行画，不扁成
/// 一条、字不露在框外（2026-12-07）。
#[test]
fn toolbar_strip_without_buttons_is_a_full_row_tall() {
    let mut strip = ToolbarStrip::new(ToolbarBar::Bottom, look());
    strip.push(
        SlotKind::Field { min: 0.0 },
        None,
        Space::new().width(iced::Length::Fill).height(15.0),
    );
    let mut element: Element<'_, Message> = strip.into();
    let mut tree = Tree::new(&element);
    let renderer =
        iced::Renderer::Secondary(iced_tiny_skia::Renderer::new(Font::DEFAULT, Pixels(16.0)));
    let node = element.as_widget_mut().layout(
        &mut tree,
        &renderer,
        &layout::Limits::new(Size::ZERO, Size::new(400.0, 48.0)),
    );
    assert_eq!(node.size().height, look().run_height);
    // 提示在这一行里竖着居中。
    assert_eq!(node.children()[0].bounds().y, (32.0 - 15.0) / 2.0);
}
