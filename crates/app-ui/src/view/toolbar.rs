//! 上下两条工具栏怎么画：每项的元素、顶部排一行还是两行、「»」的菜单。

use iced::widget::{button, container, row, text, Column, Space};
use iced::{Alignment, Element, Length, Theme};

use bennu_preview::panel_text::readable_text;
use bennu_preview::window_shell::HeaderBar;
use bennu_theme::controls::{tooltip, tooltip_bubble_style};
use bennu_theme::icons::{themed_icon, IconSymbol, IconTone};
use bennu_theme::metrics::CONTROL_HEIGHT;
use bennu_theme::segmented_buttons::{
    segment_button_look, segment_track, segmented_button, SegmentedButtonTone, SEGMENT_TRACK_INSET,
};
use bennu_theme::styles::muted_text_color;
use bennu_theme::typography::CAPTION_SIZE;

use super::address_bar::address_bar;
use super::file_context_menu::{
    CONTEXT_MENU_ITEM_HEIGHT, CONTEXT_MENU_ITEM_SPACING, CONTEXT_MENU_PADDING,
};
use super::input_look::InputLook;
use super::search_panel::search_input_panel;
use super::MENU_ICON_SIZE;
use crate::app::panes::BrowserPaneView;
use crate::app::toolbar::{
    ToolbarButtonState, ToolbarMessage, ToolbarPress, TopToolbar, TOOLBAR_ICON_SIZE,
};
use crate::app::toolbar_icons::ToolbarGlyph;
use crate::app::FileBrowser;
use crate::appearance::{context_menu_item_button_style, context_menu_style};
use crate::file_drag_hit_test_bounds::FileDragHitTestMarker;
use crate::file_drag_hit_test_marker::track_file_drag_hit_test_marker;
use crate::model::{Message, ToolbarOverflowMenuState};
use crate::toolbar::{
    editing_slot_kind, slot_kind, RowItems, SlotKind, StripEditing, StripLook, ToolbarBar,
    ToolbarItem, ToolbarStrip, TOP_METRICS,
};

const OVERFLOW_MENU_WIDTH: f32 = 230.0;
/// 顶部往下各行之间的空：和第一行在标准顶栏里上下各留的一样（`main_toolbar_height` 按同一个数算）。
const SECOND_ROW_GAP: f32 = super::window_chrome::SECOND_ROW_BOTTOM_GAP;

/// 内容顶栏就是工具栏：作用于活动窗格。`top` 是 [`FileBrowser::top_toolbar`] 这一刻的结果，
/// 高度也按它算，画的和让位的是同一份。第一行在窗口按钮旁边，往下的行从窗口按钮下面横穿过去。
pub(super) fn main_toolbar(browser: &FileBrowser, top: TopToolbar) -> HeaderBar<'_, Message> {
    let Some(pane) = browser.pane_view(browser.active_pane_id()) else {
        return HeaderBar::new();
    };
    let mut strips = top.rows.iter().enumerate().map(|(strip, row)| {
        bar_strip(
            browser,
            pane,
            BarRow {
                bar: ToolbarBar::Top,
                strip: strip as u8,
                items: row,
            },
            top_look(),
            &top.slots,
        )
    });
    let Some(first) = strips.next() else {
        return HeaderBar::new();
    };
    let below: Vec<Element<'_, Message>> = strips.collect();
    let mut header = HeaderBar::new().center(first);
    if browser.toolbar_editing.is_some() {
        header = header.arranging();
    }
    if below.is_empty() {
        header
    } else {
        header.below(Column::with_children(below).spacing(SECOND_ROW_GAP))
    }
}

/// 一条栏画成的一行：第几行（`strip`），放哪些项。
pub(super) struct BarRow<'r> {
    pub(super) bar: ToolbarBar,
    pub(super) strip: u8,
    pub(super) items: &'r RowItems,
}

/// 这条栏的项（布局下标、项）里属于这一行的排成一个 `ToolbarStrip`。编辑时：被拖起的那项
/// 不画，拖着的项要落进来的地方留一个空位，分隔和弹性空白画成看得见的一格；空着的底部条、
/// 下面那条加第二行的空行写一句「拖到这里」。
pub(super) fn bar_strip<'a>(
    browser: &'a FileBrowser,
    pane: BrowserPaneView<'a>,
    bar_row: BarRow<'_>,
    look: StripLook,
    slots: &[(Option<usize>, ToolbarItem)],
) -> Element<'a, Message> {
    let bar = bar_row.bar;
    let row_items = bar_row.items;
    let mut strip = ToolbarStrip::new(bar, look);
    let Some(editing) = &browser.toolbar_editing else {
        for (position, (index, item)) in slots.iter().enumerate() {
            if row_items.holds(position) && browser.toolbar_item_present(item) {
                strip.push(
                    slot_kind(item),
                    *index,
                    item_element(browser, pane, bar, item),
                );
            }
        }
        return strip.into();
    };

    let drag = editing.dragging();
    let lifted = drag
        .and_then(|drag| drag.lifted_from())
        .filter(|(lifted_bar, _)| *lifted_bar == bar)
        .map(|(_, index)| index);
    let lands_in = row_items.lands_in();
    strip.editing(StripEditing {
        dragging: drag.is_some(),
        lifted,
        strip: bar_row.strip,
        row: lands_in,
        revision: editing.revision,
    });
    let position_without_lifted =
        |index: usize| index - usize::from(lifted.is_some_and(|lifted| lifted < index));
    let mut gap = drag.and_then(|drag| {
        let target = drag
            .target
            .filter(|target| target.bar == bar && target.row == lands_in)?;
        Some((target.index, browser.toolbar_item_drag_width(&drag.item)))
    });
    let mut placed_any = false;
    for (position, (index, item)) in slots.iter().enumerate() {
        if !row_items.holds(position)
            || ((*index).is_some() && *index == lifted)
            || !browser.toolbar_item_present(item)
        {
            continue;
        }
        if let Some((at, width)) = gap {
            if index.is_some_and(|index| position_without_lifted(index) >= at) {
                strip.push(SlotKind::Fixed, None, Space::new().width(width));
                gap = None;
            }
        }
        placed_any |= index.is_some();
        strip.push(
            editing_slot_kind(item),
            *index,
            editing_item_element(browser, pane, bar, item),
        );
    }
    if let Some((_, width)) = gap {
        strip.push(SlotKind::Fixed, None, Space::new().width(width));
    } else if !placed_any {
        let hint = match row_items {
            RowItems::NewRow => Some(tr!("Drop items here to add a second row")),
            _ if bar == ToolbarBar::Bottom => Some(tr!("Drop items here")),
            _ => None,
        };
        if let Some(hint) = hint {
            strip.push(
                SlotKind::Field { min: 0.0 },
                None,
                container(muted_caption(hint)).center_x(Length::Fill),
            );
        }
    }
    strip.into()
}

fn top_look() -> StripLook {
    StripLook {
        metrics: TOP_METRICS,
        run_height: CONTROL_HEIGHT,
        track: Some(segment_track),
        overflow_button: |theme, status| segment_button_look(theme, status, false),
        overflow_height: CONTROL_HEIGHT - 2.0 * SEGMENT_TRACK_INSET,
        overflow_icon_size: TOOLBAR_ICON_SIZE,
        frame_outset: iced::Padding::new(4.0),
    }
}

/// 能接文件的按钮外面包一层落点标记，拖文件时量得到它。编辑时不包：那时按钮是被摆的东西。
pub(super) fn item_element<'a>(
    browser: &'a FileBrowser,
    pane: BrowserPaneView<'a>,
    bar: ToolbarBar,
    item: &ToolbarItem,
) -> Element<'a, Message> {
    let element = bare_item_element(browser, pane, bar, item);
    match browser.toolbar_item_drop_target(item) {
        Some(target) => {
            track_file_drag_hit_test_marker(element, FileDragHitTestMarker::FixedTarget { target })
        }
        None => element,
    }
}

fn bare_item_element<'a>(
    browser: &'a FileBrowser,
    pane: BrowserPaneView<'a>,
    bar: ToolbarBar,
    item: &ToolbarItem,
) -> Element<'a, Message> {
    if let Some(press) = browser.toolbar_press(item) {
        return pressable(bar, press);
    }
    match item {
        ToolbarItem::AddressBar => address_bar(browser, pane, InputLook::of(bar)),
        ToolbarItem::SearchBox => search_input_panel(browser, InputLook::of(bar)),
        ToolbarItem::SelectionSummary => super::bottom_bar::selection_summary(browser),
        ToolbarItem::KeyboardStatus => {
            super::keyboard_status::keyboard_status_label(browser, CAPTION_SIZE)
                .unwrap_or_else(|| Space::new().into())
        }
        ToolbarItem::Button(_)
        | ToolbarItem::TerminalDrawer
        | ToolbarItem::LocalSend
        | ToolbarItem::LocalSendDevice(_)
        | ToolbarItem::Separator
        | ToolbarItem::FlexibleSpace => Space::new().into(),
    }
}

/// 编辑时的样子：平时看不见的分隔、弹性空白、空着的键盘状态要画出来，其余照常。
fn editing_item_element<'a>(
    browser: &'a FileBrowser,
    pane: BrowserPaneView<'a>,
    bar: ToolbarBar,
    item: &ToolbarItem,
) -> Element<'a, Message> {
    match item {
        ToolbarItem::Separator => super::toolbar_palette::separator_mark(),
        ToolbarItem::FlexibleSpace => super::toolbar_palette::flexible_space_mark(),
        ToolbarItem::KeyboardStatus => {
            super::keyboard_status::keyboard_status_label(browser, CAPTION_SIZE)
                .unwrap_or_else(|| muted_caption(tr!("Keyboard Status")).into())
        }
        other => bare_item_element(browser, pane, bar, other),
    }
}

/// 能按的一项：顶部是分段按钮，底部是透明按钮；外面包一层悬停提示。
pub(super) fn pressable<'a>(bar: ToolbarBar, press: ToolbarPress) -> Element<'a, Message> {
    let hint = press_hint(&press);
    let (element, position): (Element<'a, Message>, _) = match bar {
        ToolbarBar::Top => (top_button(press), iced::widget::tooltip::Position::Bottom),
        ToolbarBar::Bottom => (
            super::bottom_bar::bottom_button(press),
            iced::widget::tooltip::Position::Top,
        ),
    };
    tooltip(element, hint, position).into()
}

pub(super) fn top_button<'a>(press: ToolbarPress) -> Element<'a, Message> {
    let (tone, icon_tone) = match press.state {
        ToolbarButtonState::Ready => (SegmentedButtonTone::Normal, IconTone::Normal),
        ToolbarButtonState::Lit => (SegmentedButtonTone::Selected, IconTone::Selected),
        ToolbarButtonState::Unavailable => (SegmentedButtonTone::Disabled, IconTone::Muted),
    };
    segmented_button(
        glyph(press.icon, icon_tone, TOOLBAR_ICON_SIZE),
        tone,
        press.message,
    )
    .into()
}

/// 按钮上的图标：内置图标按色调上色；用户换的图片原样画，按不了时淡一些。
pub(super) fn glyph<'a>(glyph: ToolbarGlyph, tone: IconTone, size: f32) -> Element<'a, Message> {
    match glyph {
        ToolbarGlyph::Symbol(symbol) => themed_icon(symbol, tone, size).into(),
        ToolbarGlyph::Picture(handle) => iced::widget::image(handle)
            .width(size)
            .height(size)
            .content_fit(iced::ContentFit::Contain)
            .opacity(if matches!(tone, IconTone::Muted) {
                0.45_f32
            } else {
                1.0
            })
            .into(),
    }
}

/// 悬停提示：名字，后面灰色的快捷键（有的话）。
fn press_hint<'a>(press: &ToolbarPress) -> Element<'a, Message> {
    let mut content = row![readable_text(press.name.clone())]
        .spacing(10)
        .align_y(Alignment::Center);
    if let Some(key) = press.key {
        content = content.push(muted_caption(key.display_label()));
    }
    container(content)
        .padding([5, 8])
        .style(tooltip_bubble_style)
        .into()
}

pub(super) fn muted_caption<'a>(label: String) -> iced::widget::Text<'a, Theme> {
    text(label)
        .size(CAPTION_SIZE)
        .style(|theme: &Theme| text::Style {
            color: Some(muted_text_color(theme)),
        })
}

/// 右键一条栏：只有「自定义工具栏…」，移除只在编辑时拖出栏外。
pub(super) fn toolbar_menu_panel<'a>() -> Element<'a, Message> {
    let content = Column::new()
        .spacing(CONTEXT_MENU_ITEM_SPACING)
        .padding(CONTEXT_MENU_PADDING)
        .push(menu_entry(
            IconSymbol::Pencil,
            tr!("Customize Toolbars…"),
            Message::Toolbar(ToolbarMessage::CustomizeRequested),
        ));
    container(content)
        .width(Length::Fixed(OVERFLOW_MENU_WIDTH))
        .style(context_menu_style)
        .into()
}

fn menu_entry<'a>(icon: IconSymbol, label: String, message: Message) -> Element<'a, Message> {
    button(
        row![
            themed_icon(icon, IconTone::Normal, MENU_ICON_SIZE),
            readable_text(label).width(Length::Fill),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .on_press(message)
    .width(Length::Fill)
    .height(Length::Fixed(CONTEXT_MENU_ITEM_HEIGHT))
    .style(context_menu_item_button_style())
    .into()
}

/// 「»」的菜单：收起的按钮一项一行，和右键菜单一个样子；做不了的变灰，开着的右边打勾。
pub(super) fn toolbar_overflow_menu_panel<'a>(
    browser: &'a FileBrowser,
    menu: &ToolbarOverflowMenuState,
) -> Element<'a, Message> {
    let items = browser.user_config().toolbars.items(menu.bar);
    let mut content = Column::new()
        .spacing(CONTEXT_MENU_ITEM_SPACING)
        .padding(CONTEXT_MENU_PADDING);
    for press in menu
        .items
        .iter()
        .filter_map(|&index| browser.toolbar_press(items.get(index)?))
    {
        let icon_tone = match press.state {
            ToolbarButtonState::Unavailable => IconTone::Muted,
            ToolbarButtonState::Ready | ToolbarButtonState::Lit => IconTone::Normal,
        };
        let mut line = row![
            glyph(press.icon, icon_tone, MENU_ICON_SIZE),
            readable_text(press.name).width(Length::Fill),
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        if let Some(key) = press.key {
            line = line.push(muted_caption(key.display_label()));
        }
        if press.state == ToolbarButtonState::Lit {
            line = line.push(themed_icon(
                IconSymbol::Check,
                IconTone::Normal,
                MENU_ICON_SIZE,
            ));
        }
        let mut entry = button(line)
            .width(Length::Fill)
            .height(Length::Fixed(CONTEXT_MENU_ITEM_HEIGHT))
            .style(context_menu_item_button_style());
        if press.state != ToolbarButtonState::Unavailable {
            entry = entry.on_press(press.message);
        }
        content = content.push(entry);
    }
    container(content)
        .width(Length::Fixed(OVERFLOW_MENU_WIDTH))
        .style(context_menu_style)
        .into()
}

#[cfg(test)]
#[path = "toolbar_tests.rs"]
pub(crate) mod layout_tests;
