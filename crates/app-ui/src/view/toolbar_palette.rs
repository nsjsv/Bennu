//! 编辑工具栏时的面板、淡罩、跟着指针走的那一项，以及分隔、弹性空白在编辑时的画法。

use iced::widget::{column, container, mouse_area, row, scrollable, stack, text, Column, Space};
use iced::{Alignment, Background, Border, Color, Element, Length, Shadow, Theme, Vector};

use bennu_preview::panel_text::readable_text;
use bennu_theme::controls::{destructive_button, normal_button, suggested_button, text_field};
use bennu_theme::icons::{themed_icon, IconSymbol, IconTone};
use bennu_theme::metrics::{CONTROL_HEIGHT, CONTROL_RADIUS, ROW_RADIUS};
use bennu_theme::scrollbar::{enhanced_scrollbar, ScrollbarAxis};
use bennu_theme::segmented_buttons::{segment_track, SEGMENT_TRACK_INSET};
use bennu_theme::styles::muted_text_color;
use bennu_theme::typography::{BOLD, CAPTION_SIZE};
use bennu_theme::ui_colors;

use super::dialog::Dialog;
use super::toolbar::{glyph, muted_caption, top_button};
use crate::app::smooth_scroll::{smooth_scroll, smooth_scroll_id};
use crate::app::toolbar::{ToolbarMessage, TOOLBAR_ICON_SIZE};
use crate::app::toolbar_editing::{
    ToolbarDrag, ToolbarDragOrigin, ToolbarEditing, ToolbarEditingMessage,
};
use crate::app::toolbar_icons::ToolbarGlyph;
use crate::app::FileBrowser;
use crate::appearance::{enhanced_scrollbar_style, enhanced_vertical_scrollbar_direction};
use crate::model::{Message, ScrollbarRegion};
use crate::shortcuts::{ShortcutAction, ShortcutGroup, ShortcutTarget};
use crate::toolbar::{
    ToolbarItem, ADDRESS_BAR_MIN_WIDTH, EDITING_FLEXIBLE_SPACE_MIN_WIDTH, EDITING_SEPARATOR_WIDTH,
};

/// 面板尽量大：项目多，小了一屏只看得到两三行（2026-12-07 用户：「窗口可看到的内容太少了」）。
/// 宽放得下一行 7 格；高撑到安全区为止、最多这么高。窗口小时两样都按安全区收。
const PALETTE_WIDTH: f32 = 720.0;
const PALETTE_MAX_HEIGHT: f32 = 720.0;
const TILE_WIDTH: f32 = 84.0;
const TILE_ICON_BOX: f32 = 32.0;
const TILE_PADDING_Y: f32 = 8.0;
const TILE_LABEL_SPACING: f32 = 6.0;
/// 名字最多两行（「在新标签页打开」「用选中项新建文件夹」都要两行），再长就省略、悬停看全名。
const TILE_LABEL_LINE_HEIGHT: f32 = 15.0;
const TILE_LABEL_LINES: f32 = 2.0;
const TILE_HEIGHT: f32 = TILE_PADDING_Y * 2.0
    + TILE_ICON_BOX
    + TILE_LABEL_SPACING
    + TILE_LABEL_LINE_HEIGHT * TILE_LABEL_LINES;
const TILE_SPACING: f32 = 4.0;
/// 已经放进栏的瓦片淡到这么多。
const PLACED_TILE_OPACITY: f32 = 0.35;
/// 淡罩最深时的不透明度。
const SCRIM_OPACITY: f32 = 0.18;
/// 面板进场时从下面多远升上来。
const PALETTE_RISE: f32 = 8.0;

/// 面板里的一格：哪一项、什么图标（动作、设备换过的画换上的）、叫什么。
struct PaletteEntry {
    item: ToolbarItem,
    icon: ToolbarGlyph,
    label: String,
}

/// 面板里的一组：「栏里的元素」、LocalSend、各快捷键分组、「动作」。
struct PaletteSection {
    title: String,
    entries: Vec<PaletteEntry>,
}

fn element_entry(item: ToolbarItem) -> PaletteEntry {
    let (icon, label) = match &item {
        ToolbarItem::AddressBar => (IconSymbol::TextCursorInput, tr!("Address Bar")),
        ToolbarItem::SearchBox => (IconSymbol::Search, tr!("Search Box")),
        ToolbarItem::SelectionSummary => (IconSymbol::Sigma, tr!("Selection Summary")),
        ToolbarItem::KeyboardStatus => (IconSymbol::Keyboard, tr!("Keyboard Status")),
        ToolbarItem::TerminalDrawer => (IconSymbol::Terminal, tr!("Show or Hide Terminal")),
        ToolbarItem::LocalSend => (IconSymbol::Send, tr!("LocalSend")),
        ToolbarItem::Separator => (IconSymbol::SeparatorVertical, tr!("Separator")),
        ToolbarItem::FlexibleSpace => (IconSymbol::MoveHorizontal, tr!("Flexible Space")),
        ToolbarItem::Button(_) | ToolbarItem::LocalSendDevice(_) => {
            unreachable!("按钮、收藏设备各有自己的样子，不走这里")
        }
    };
    PaletteEntry {
        item,
        icon: ToolbarGlyph::Symbol(icon),
        label,
    }
}

fn palette_sections(browser: &FileBrowser) -> Vec<PaletteSection> {
    let mut sections = vec![PaletteSection {
        title: tr!("Bar Elements"),
        entries: [
            ToolbarItem::AddressBar,
            ToolbarItem::SearchBox,
            ToolbarItem::SelectionSummary,
            ToolbarItem::KeyboardStatus,
            ToolbarItem::TerminalDrawer,
            ToolbarItem::Separator,
            ToolbarItem::FlexibleSpace,
        ]
        .into_iter()
        .map(element_entry)
        .collect(),
    }];
    // LocalSend 紧跟在后面，不用往下翻：入口和每台收藏的设备。
    let mut local_send = vec![element_entry(ToolbarItem::LocalSend)];
    local_send.extend(
        browser
            .user_config()
            .transfer_favorite_devices
            .iter()
            .map(|favorite| {
                let item = ToolbarItem::LocalSendDevice(favorite.fingerprint.clone());
                PaletteEntry {
                    icon: browser.toolbar_glyph(
                        &item,
                        super::local_send_tiles::device_icon(favorite.device_type.as_deref()),
                    ),
                    item,
                    label: favorite.alias.clone(),
                }
            }),
    );
    sections.push(PaletteSection {
        title: tr!("LocalSend"),
        entries: local_send,
    });
    let mut group: Option<ShortcutGroup> = None;
    for &action in ShortcutAction::all() {
        if group != Some(action.group()) {
            group = Some(action.group());
            sections.push(PaletteSection {
                title: action.group().label(),
                entries: Vec::new(),
            });
        }
        if let Some(section) = sections.last_mut() {
            section.entries.push(PaletteEntry {
                item: ToolbarItem::Button(ShortcutTarget::Builtin(action)),
                icon: ToolbarGlyph::Symbol(action.icon()),
                label: action.label(),
            });
        }
    }
    let actions: Vec<PaletteEntry> = browser
        .action_library
        .shortcut_targets()
        .map(|(id, name)| {
            let item = ToolbarItem::Button(ShortcutTarget::Action(id));
            PaletteEntry {
                icon: browser.toolbar_glyph(&item, crate::app::toolbar::ACTION_ICON),
                item,
                label: name.to_owned(),
            }
        })
        .collect();
    if !actions.is_empty() {
        sections.push(PaletteSection {
            title: tr!("Actions"),
            entries: actions,
        });
    }
    sections
}

/// 按名字筛：小写包含，或者拼音首字母打头（和打字跳转同一套）。
fn entry_matches(label: &str, needle: &str) -> bool {
    needle.is_empty()
        || label.to_lowercase().contains(needle)
        || file_core::type_ahead::name_matches(label, needle)
}

/// 编辑时中间的面板：项目列表；右键动作、设备时换成更改图标页。进场时从下面升上来一点。
pub(super) fn toolbar_palette<'a>(
    browser: &'a FileBrowser,
    editing: &'a ToolbarEditing,
) -> Element<'a, Message> {
    let dialog = match &editing.icon_choice {
        Some(item) => super::toolbar_icon_chooser::toolbar_icon_chooser(
            browser,
            item,
            PALETTE_WIDTH,
            PALETTE_MAX_HEIGHT,
        ),
        None => palette_dialog(browser, editing),
    };
    // 上边多垫的空随进度收掉。面板撑满安全区高、自己竖着居中（高度 Fill 的浮层不套兜底滚动）。
    let rise =
        PALETTE_RISE * (1.0 - bennu_theme::animation::ease_out_cubic(editing.enter_progress()));
    container(dialog)
        .padding(iced::Padding {
            top: 2.0 * rise,
            ..iced::Padding::default()
        })
        .center_y(Length::Fill)
        .into()
}

fn palette_dialog<'a>(
    browser: &'a FileBrowser,
    editing: &'a ToolbarEditing,
) -> Element<'a, Message> {
    let needle = editing.filter.trim().to_lowercase();
    let layout = &browser.user_config().toolbars;
    let mut groups = Column::new().spacing(14).width(Length::Fill);
    for section in palette_sections(browser) {
        let tiles: Vec<Element<'a, Message>> = section
            .entries
            .into_iter()
            .filter(|entry| entry_matches(&entry.label, &needle))
            .map(|entry| {
                let placed = !entry.item.repeatable() && layout.contains(&entry.item);
                palette_tile(entry, placed)
            })
            .collect();
        if tiles.is_empty() {
            continue;
        }
        groups = groups.push(
            column![
                text(section.title)
                    .size(CAPTION_SIZE)
                    .font(BOLD)
                    .style(|theme: &Theme| text::Style {
                        color: Some(muted_text_color(theme)),
                    }),
                iced::widget::Row::with_children(tiles)
                    .spacing(TILE_SPACING)
                    .wrap()
                    .vertical_spacing(TILE_SPACING),
            ]
            .spacing(6),
        );
    }

    let region = ScrollbarRegion::ToolbarPalette;
    let smooth = smooth_scroll(&region);
    let scroller = scrollable(smooth.capture(groups))
        .id(smooth_scroll_id(&region))
        .direction(enhanced_vertical_scrollbar_direction())
        .style(enhanced_scrollbar_style)
        .height(Length::Fill)
        .width(Length::Fill);
    let body = column![
        text_field(&tr!("Find an item"), &editing.filter)
            .on_input(|filter| editing_message(ToolbarEditingMessage::FilterChanged(filter)))
            .width(Length::Fill),
        smooth.drive(enhanced_scrollbar(scroller, ScrollbarAxis::Vertical)),
    ]
    .spacing(12)
    .height(Length::Fill);

    // 恢复默认：同一颗按钮两段式，第一次变红待确认，再点一次才恢复（和右键菜单设置页一样）。
    let reset: Element<'a, Message> = if editing.reset_confirmation {
        destructive_button(readable_text(tr!("Click Again to Reset")))
            .on_press(editing_message(ToolbarEditingMessage::ResetConfirmed))
            .into()
    } else {
        normal_button(readable_text(tr!("Restore defaults")))
            .on_press(editing_message(ToolbarEditingMessage::ResetRequested))
            .into()
    };
    let done = suggested_button(readable_text(tr!("Done")))
        .on_press(editing_message(ToolbarEditingMessage::Finished))
        .into();

    Dialog::new(tr!("Customize Toolbars"), body)
        .subtitle(tr!(
            "Drag items onto the bars at the top or bottom; drag one off a bar to remove it. Buttons next to each other join into one group, and a separator between them splits it. Right-click an action or device on a bar to change its icon."
        ))
        .leading_action(reset)
        .actions(vec![done])
        .width(PALETTE_WIDTH)
        .fill_height(PALETTE_MAX_HEIGHT)
        .into()
}

fn editing_message(message: ToolbarEditingMessage) -> Message {
    Message::Toolbar(ToolbarMessage::Editing(message))
}

/// 一格：上面圆角底槽里放图标，下面名字。已经放进栏的淡掉、拖不起来（分隔、弹性空白总能拖）。
fn palette_tile<'a>(entry: PaletteEntry, placed: bool) -> Element<'a, Message> {
    let tone = if placed {
        IconTone::Muted
    } else {
        IconTone::Normal
    };
    let icon_box = container(glyph(entry.icon, tone, TOOLBAR_ICON_SIZE))
        .center(Length::Fixed(TILE_ICON_BOX))
        .style(move |theme: &Theme| faded(segment_track(theme), placed));
    // 量着排：两行放不下才省略，省略了悬停出全名（和网格里的文件名同一个控件）。
    let label = container(
        bennu_theme::measured_text::measured_middle_ellipsized_centered_text_with_hint(
            entry.label.clone(),
            CAPTION_SIZE,
            TILE_LABEL_LINE_HEIGHT,
            bennu_theme::controls::full_name_bubble(entry.label),
        ),
    )
    .width(Length::Fill)
    .height(Length::Fixed(TILE_LABEL_LINE_HEIGHT * TILE_LABEL_LINES))
    .style(move |theme: &Theme| container::Style {
        text_color: placed.then(|| muted_text_color(theme)),
        ..container::Style::default()
    });
    let tile = container(
        column![icon_box, label]
            .spacing(TILE_LABEL_SPACING)
            .align_x(Alignment::Center),
    )
    .padding([TILE_PADDING_Y, 4.0])
    .width(Length::Fixed(TILE_WIDTH))
    .height(Length::Fixed(TILE_HEIGHT))
    .clip(true);
    if placed {
        return bennu_theme::controls::tooltip(
            tile,
            bennu_theme::controls::full_name_bubble(tr!("Already in a toolbar")),
            iced::widget::tooltip::Position::Bottom,
        )
        .into();
    }
    mouse_area(hover_highlight(tile))
        .on_press(editing_message(ToolbarEditingMessage::DragStarted(
            ToolbarDragOrigin::Palette(entry.item),
        )))
        .interaction(iced::mouse::Interaction::Grab)
        .into()
}

fn faded(mut style: container::Style, placed: bool) -> container::Style {
    if placed {
        style.background = style.background.map(|background| {
            bennu_theme::styles::scale_background_alpha(background, PLACED_TILE_OPACITY)
        });
    }
    style
}

/// 悬停时铺一层和设置里的行一样的淡底。
fn hover_highlight<'a>(tile: container::Container<'a, Message>) -> Element<'a, Message> {
    iced::widget::hover(
        tile,
        container(Space::new())
            .width(Length::Fixed(TILE_WIDTH))
            .height(Length::Fixed(TILE_HEIGHT))
            .style(|theme: &Theme| container::Style {
                background: Some(Background::Color(Color {
                    a: 0.06,
                    ..ui_colors(theme).on_surface
                })),
                border: Border {
                    radius: ROW_RADIUS.into(),
                    ..Border::default()
                },
                ..container::Style::default()
            }),
    )
}

/// 盖住文件区和侧栏的淡罩：编辑时那里点了没反应，上下两条栏露在外面。
pub(super) fn toolbar_editing_scrim<'a>(
    editing: &ToolbarEditing,
    width: f32,
    height: f32,
) -> Element<'a, Message> {
    let opacity = SCRIM_OPACITY * bennu_theme::animation::ease_out_cubic(editing.enter_progress());
    container(Space::new())
        .width(Length::Fixed(width))
        .height(Length::Fixed(height))
        .style(move |_theme: &Theme| container::Style {
            background: Some(Background::Color(Color {
                a: opacity,
                ..Color::BLACK
            })),
            ..container::Style::default()
        })
        .into()
}

/// 跟着指针走的那一项：长得像它在栏里的样子，带一层软阴影；从栏上拖起、拖到栏外时右上角
/// 一个「−」，表示松手就移除。
pub(super) fn drag_ghost<'a>(browser: &FileBrowser, drag: &ToolbarDrag) -> Element<'a, Message> {
    let body: Element<'a, Message> = match browser.toolbar_press(&drag.item) {
        Some(press) => container(top_button(press))
            .padding(SEGMENT_TRACK_INSET)
            .style(segment_track)
            .into(),
        None => item_stand_in(&drag.item),
    };
    let lifted = container(body).style(|theme: &Theme| container::Style {
        shadow: Shadow {
            color: Color {
                a: 0.25,
                ..Color::BLACK
            },
            offset: Vector::new(0.0, 3.0),
            blur_radius: 10.0,
        },
        border: Border {
            radius: CONTROL_RADIUS.into(),
            ..Border::default()
        },
        background: Some(Background::Color(ui_colors(theme).background)),
        ..container::Style::default()
    });
    let removing = drag.target.is_none() && matches!(drag.origin, ToolbarDragOrigin::Bar { .. });
    if !removing {
        return lifted.into();
    }
    stack![
        container(lifted).padding(iced::Padding {
            top: 6.0,
            right: 6.0,
            ..iced::Padding::default()
        }),
        container(removal_badge())
            .width(Length::Fill)
            .align_x(iced::alignment::Horizontal::Right),
    ]
    .into()
}

fn removal_badge<'a>() -> Element<'a, Message> {
    container(themed_icon(IconSymbol::Minus, IconTone::OnAccent, 10.0))
        .center(Length::Fixed(14.0))
        .style(|theme: &Theme| container::Style {
            background: Some(Background::Color(ui_colors(theme).error)),
            border: Border {
                radius: 7.0.into(),
                ..Border::default()
            },
            ..container::Style::default()
        })
        .into()
}

/// 不是按钮的项被拖着时的样子：输入框画成同样大小、同样底色的框，写上名字。
fn item_stand_in<'a>(item: &ToolbarItem) -> Element<'a, Message> {
    let entry = element_entry(item.clone());
    let width = match item {
        ToolbarItem::AddressBar => ADDRESS_BAR_MIN_WIDTH,
        ToolbarItem::SearchBox => 140.0,
        ToolbarItem::Separator => return separator_mark(),
        ToolbarItem::FlexibleSpace => return flexible_space_mark(),
        _ => 96.0,
    };
    container(
        row![
            glyph(entry.icon, IconTone::Muted, TOOLBAR_ICON_SIZE),
            muted_caption(entry.label),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .padding([0.0, 10.0])
    .center_y(Length::Fixed(CONTROL_HEIGHT))
    .width(Length::Fixed(width))
    .style(|theme: &Theme| {
        let field = bennu_theme::controls::text_field_style(
            theme,
            iced::widget::text_input::Status::Active,
        );
        container::Style {
            background: Some(field.background),
            border: field.border,
            ..container::Style::default()
        }
    })
    .into()
}

/// 编辑时的分隔：一条圆头灰竖线。
pub(super) fn separator_mark<'a>() -> Element<'a, Message> {
    container(
        container(Space::new())
            .width(Length::Fixed(2.0))
            .height(Length::Fixed(18.0))
            .style(|theme: &Theme| container::Style {
                background: Some(Background::Color(muted_text_color(theme))),
                border: Border {
                    radius: 1.0.into(),
                    ..Border::default()
                },
                ..container::Style::default()
            }),
    )
    .center_x(Length::Fixed(EDITING_SEPARATOR_WIDTH))
    .center_y(Length::Fixed(CONTROL_HEIGHT))
    .into()
}

/// 编辑时的弹性空白：一个细边圆角框，中间一个左右箭头，撑满它分到的宽度。
pub(super) fn flexible_space_mark<'a>() -> Element<'a, Message> {
    container(
        container(themed_icon(
            IconSymbol::MoveHorizontal,
            IconTone::Muted,
            14.0,
        ))
        .center(Length::Fill)
        .style(|theme: &Theme| container::Style {
            border: Border {
                color: Color {
                    a: 0.35,
                    ..muted_text_color(theme)
                },
                width: 1.0,
                radius: (CONTROL_RADIUS - 2.0).into(),
            },
            ..container::Style::default()
        }),
    )
    .padding([2.0, 4.0])
    .width(Length::Fill)
    .height(Length::Fixed(CONTROL_HEIGHT))
    .into()
}

/// 拖着走的那一项的左上角：让指针落在它中间偏上。
pub(super) fn drag_ghost_origin(browser: &FileBrowser, drag: &ToolbarDrag) -> iced::Point {
    let cursor = browser.cursor_or_origin();
    let width = browser
        .toolbar_item_drag_width(&drag.item)
        .max(EDITING_FLEXIBLE_SPACE_MIN_WIDTH);
    iced::Point::new(cursor.x - width / 2.0, cursor.y - CONTROL_HEIGHT / 2.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// LocalSend 一组紧跟「栏里的元素」：入口，再是每台收藏的设备。
    #[test]
    fn the_palette_offers_local_send_and_each_favorite_device_up_front() {
        let mut user_config = crate::config::default_user_config();
        user_config
            .transfer_favorite_devices
            .push(crate::config::FavoriteTransferDevice {
                fingerprint: "PHONE".to_owned(),
                alias: "Pixel".to_owned(),
                custom_alias: false,
                address: None,
                device_type: Some("mobile".to_owned()),
                added_at: String::new(),
            });
        let (browser, _) = FileBrowser::new(user_config);

        let sections = palette_sections(&browser);
        let local_send = &sections[1];
        assert_eq!(local_send.title, tr!("LocalSend"));
        let items: Vec<&ToolbarItem> = local_send.entries.iter().map(|entry| &entry.item).collect();
        assert_eq!(
            items,
            [
                &ToolbarItem::LocalSend,
                &ToolbarItem::LocalSendDevice("PHONE".to_owned())
            ]
        );
        assert_eq!(local_send.entries[1].label, "Pixel");
    }
}
