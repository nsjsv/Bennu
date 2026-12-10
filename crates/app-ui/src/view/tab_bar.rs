use iced::widget::{button, container, mouse_area, scrollable, Row, Space};
use iced::{Alignment, Element, Length};

use super::{
    tab_motion, tab_title_content, themed_icon, BrowserPaneView, FileBrowser, IconSymbol, IconTone,
    Message, TAB_BAR_EXPANDED_HEIGHT, TAB_CLOSE_ICON_SIZE, TAB_CLOSE_SLOT_WIDTH, TAB_FILL_PORTION,
    TAB_MIN_WIDTH, TAB_SPACING, TAB_STRIP_PADDING_X,
};
use crate::app::smooth_scroll::{smooth_scroll, smooth_scroll_id};
use crate::appearance::{selected_tab_item_style, tab_item_style, tab_strip_style};
use crate::file_drag_hit_test_bounds::FileDragHitTestMarker;
use crate::file_drag_hit_test_marker::track_file_drag_hit_test_marker;
use crate::model::{
    BrowserLocation, BrowserPaneId, FileDropSessionIdentity, FileDropTarget, ScrollbarRegion,
    TabDropDestination, TabFileDropTarget, TabStripScroll,
};
use bennu_theme::controls::icon_button_style;
use bennu_theme::horizontal_overflow::{overflow_content, overflow_viewport, HorizontalOverflow};
use bennu_theme::scroll_report::report_scroll;
use bennu_theme::scrollbar::{enhanced_scrollbar, ScrollbarAxis};
use bennu_theme::styles::{enhanced_horizontal_scrollbar_direction, enhanced_scrollbar_style};

mod title_beside_close;
use title_beside_close::title_beside_close;

pub(super) fn tab_bar<'a>(
    browser: &'a FileBrowser,
    pane: BrowserPaneView<'a>,
) -> Element<'a, Message> {
    let reveal_fraction = pane.tab_bar_reveal_fraction;
    if reveal_fraction <= f32::EPSILON && pane.tabs.len() <= 1 {
        return Space::new().height(Length::Fixed(0.0)).into();
    }

    let mut tabs = Row::new()
        .spacing(TAB_SPACING)
        .align_y(Alignment::Center)
        .width(Length::Fill);
    // 每个标签不窄于 TAB_MIN_WIDTH：放得下时平分铺满；放不下时按它排，标签条左右滚动，不挤。
    // 开关动画里的标签按它伸缩到的那一截算。
    let mut natural_width =
        2.0 * TAB_STRIP_PADDING_X + TAB_SPACING * pane.tabs.len().saturating_sub(1) as f32;
    for tab in pane.tabs {
        natural_width += TAB_MIN_WIDTH * pane.tab_width_fraction(tab.id);
        tabs = tabs.push(tab_button(
            browser,
            pane.id,
            tab.id,
            &tab.location,
            tab.file_drop_destination(),
            tab.id == pane.active_tab_id,
            pane.tab_width_fraction(tab.id),
            pane.tab_shift_offset(tab.id),
        ));
    }

    let pane_id = pane.id;
    let tab_count = pane.tabs.len();
    let overflow = HorizontalOverflow::new(natural_width);
    let region = ScrollbarRegion::TabStrip(pane_id);
    let smooth = smooth_scroll(&region);
    let content = container(tabs).padding([3.0, TAB_STRIP_PADDING_X]);
    let strip = scrollable(smooth.capture(overflow_content(overflow.clone(), content)))
        .id(smooth_scroll_id(&region))
        .direction(enhanced_horizontal_scrollbar_direction())
        .style(enhanced_scrollbar_style)
        .width(Length::Fill)
        .height(Length::Fixed(TAB_BAR_EXPANDED_HEIGHT * reveal_fraction));
    let strip = report_scroll(
        smooth.drive(enhanced_scrollbar(strip, ScrollbarAxis::Horizontal)),
        0.0..0.0,
        move |position, _| {
            Message::TabStripScrolled(
                pane_id,
                TabStripScroll {
                    offset_x: position.offset.x,
                    viewport_width: position.bounds.width,
                    content_width: position.content_bounds.width,
                    tab_count,
                },
            )
        },
    );
    // 竖着滚滚轮切标签页；横向滚动区不认领竖向滚轮，事件落到这里。
    mouse_area(
        container(overflow_viewport(overflow, strip))
            .width(Length::Fill)
            .style(tab_strip_style),
    )
    .on_scroll(move |delta| Message::TabStripWheeled(pane_id, delta))
    .into()
}

fn tab_button<'a>(
    browser: &'a FileBrowser,
    pane_id: BrowserPaneId,
    tab_id: usize,
    location: &BrowserLocation,
    destination: Option<TabDropDestination>,
    is_active: bool,
    width_fraction: f32,
    shift_offset: f32,
) -> Element<'a, Message> {
    // 搜索结果标签没有能放文件进去的地方，不是落点。
    let target = destination.map(|destination| TabFileDropTarget {
        pane_id,
        tab_id,
        destination,
    });
    let is_file_drop_target = target.as_ref().is_some_and(|target| {
        browser.file_drop_session.as_ref().is_some_and(|session| {
            session.hovered_target.as_ref() == Some(&FileDropTarget::Tab(target.clone()))
        })
    });
    // 没选中的标签平时不排 ×，窄了把地方让给名字；指针压上去才出 ×。标题都在整个标签里居中，
    // 带 × 时放不下才往左让开它（`title_beside_close`），短标题出不出 × 都不跳。中键照样关。
    let shows_close = is_active || browser.hovered_tab() == Some((pane_id, tab_id));
    let label: Element<'a, Message> = if shows_close {
        title_beside_close(
            tab_title_content(location),
            button(themed_icon(
                IconSymbol::Close,
                IconTone::Normal,
                TAB_CLOSE_ICON_SIZE,
            ))
            .on_press(Message::TabCloseRequested(pane_id, tab_id))
            .padding([2, 2])
            .width(Length::Fixed(TAB_CLOSE_SLOT_WIDTH))
            .style(icon_button_style),
        )
    } else {
        container(tab_title_content(location))
            .center_x(Length::Fill)
            .into()
    };

    let tab = container(label)
        .padding([4, 8])
        .width(Length::Fill)
        .clip(true)
        .style(if is_active || is_file_drop_target {
            selected_tab_item_style
        } else {
            tab_item_style
        });
    let tab: Element<'a, Message> = match &target {
        Some(target) => track_file_drag_hit_test_marker(
            tab,
            FileDragHitTestMarker::Tab {
                target: target.clone(),
            },
        ),
        None => tab.into(),
    };
    let tab = tab_motion::translated(tab, shift_offset, 0.0);
    let iced_file_drop_gesture_id =
        browser
            .file_drop_session
            .as_ref()
            .and_then(|session| match session.identity {
                FileDropSessionIdentity::Iced(gesture_id) => Some(gesture_id),
                FileDropSessionIdentity::Wayland(_) | FileDropSessionIdentity::X11(_) => None,
            });
    let pointer_area = mouse_area(tab)
        .on_press(Message::TabPressed(pane_id, tab_id))
        .on_middle_press(Message::TabCloseRequested(pane_id, tab_id))
        .interaction(iced::mouse::Interaction::Pointer);
    let pointer_area = match (iced_file_drop_gesture_id, target) {
        (Some(gesture_id), Some(target)) => pointer_area
            .on_enter(Message::TabFileDropEntered(gesture_id, target.clone()))
            .on_exit(Message::TabFileDropExited(gesture_id, target.clone()))
            .on_release(Message::TabFileDropReleased(gesture_id, target)),
        (Some(_), None) => pointer_area,
        (None, _) => pointer_area
            .on_enter(Message::TabPointerEntered(pane_id, tab_id))
            .on_exit(Message::TabPointerLeft(pane_id, tab_id))
            .on_release(Message::TabDragFinished),
    };

    container(pointer_area)
        .width(Length::FillPortion(tab_width_portion(width_fraction)))
        .into()
}

fn tab_width_portion(intro_fraction: f32) -> u16 {
    ((TAB_FILL_PORTION as f32) * intro_fraction.clamp(0.0, 1.0))
        .round()
        .max(1.0) as u16
}
