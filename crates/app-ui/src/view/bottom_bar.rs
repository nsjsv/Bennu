//! 底部抽屉：底部条（第二条可自定义的工具栏）在上，展开的终端在下。底部条终端展开时也在，
//! 夹在文件区和终端之间；它空着的地方就是抽屉的拉手，按住上下拖调终端高度。底部条一项都
//! 没有时不显示，终端用它自己那条拖动线。

use iced::alignment::Vertical;
use iced::mouse::Interaction;
use iced::widget::{button, column, container, mouse_area, row, space, stack, text, Column};
use iced::{Element, Length, Theme};

use bennu_theme::icons::{themed_icon, IconSymbol, IconTone};
use bennu_theme::typography::CAPTION_SIZE;

use super::toolbar::{bar_strip, BarRow};
use crate::app::toolbar::{ToolbarButtonState, ToolbarPress};
use crate::app::FileBrowser;
use crate::model::Message;
use crate::terminal_panel::{TerminalPanelMessage, PANEL_HORIZONTAL_PADDING};
use crate::toolbar::{StripLook, StripMetrics, ToolbarBar, ToolbarItem};

/// 底部条一行的高度；顶上另有 1px 分隔线。放进来的地址栏、搜索框也是这一行高的紧凑样子
/// （`InputLook::BOTTOM`），不把这条撑高。
const BOTTOM_ROW_HEIGHT: f32 = 27.0;
const DIVIDER_LINE_HEIGHT: f32 = 1.0;
/// 底部条上的按钮：透明、正方形，撑满一行高。
const BOTTOM_BUTTON_SIZE: f32 = BOTTOM_ROW_HEIGHT;
const BOTTOM_BUTTON_ICON_SIZE: f32 = 15.0;
/// 底部条右边贴着窗口边，按钮离边近一点；左边和终端标签条、终端文字对齐。
const BOTTOM_BAR_PADDING_RIGHT: f32 = 6.0;
/// 编辑时描的框离底部条四边的距离。
const EDITING_FRAME_MARGIN: f32 = 3.0;

/// 底部没有底槽；文字项之间空得比顶部开（和自定义之前的统计、键盘状态之间一样）。
const BOTTOM_METRICS: StripMetrics = StripMetrics {
    cluster_spacing: 18.0,
    run_inset: 0.0,
    overflow_width: BOTTOM_BUTTON_SIZE,
};

/// 选中统计里的图标、字号和组内间距。
const SUMMARY_ICON_SIZE: f32 = 13.0;
const SUMMARY_TEXT_SIZE: f32 = CAPTION_SIZE;
const GROUP_SPACING: f32 = 6.0;

/// 底部条此刻的高度；一项都没有时为 0（不显示），编辑时空着也留出来好往里放。
fn bottom_bar_height(browser: &FileBrowser) -> f32 {
    let present = browser
        .user_config()
        .toolbars
        .items(ToolbarBar::Bottom)
        .iter()
        .any(|item| browser.toolbar_item_present(item));
    if !present && browser.toolbar_editing.is_none() {
        0.0
    } else {
        DIVIDER_LINE_HEIGHT + browser.bottom_toolbar_rows().len() as f32 * BOTTOM_ROW_HEIGHT
    }
}

/// 底部抽屉此刻的高度：悬浮面板安全区、右侧停靠区都按它让出底部，和画出来的是同一个来源。
pub(crate) fn bottom_drawer_height(browser: &FileBrowser) -> f32 {
    bottom_bar_height(browser) + crate::terminal_panel::view::terminal_panel_height(browser)
}

pub(crate) fn bottom_drawer(browser: &FileBrowser) -> Element<'_, Message> {
    let mut drawer = column![];
    let bar_height = bottom_bar_height(browser);
    if bar_height > 0.0 {
        if let Some(bar) = bottom_bar(browser, bar_height) {
            drawer = drawer.push(bar);
        }
    }
    if let Some(terminal) = crate::terminal_panel::view::terminal_panel(browser) {
        drawer = drawer.push(terminal);
    }
    drawer.width(Length::Fill).into()
}

fn bottom_bar(browser: &FileBrowser, height: f32) -> Option<Element<'_, Message>> {
    let pane = browser.pane_view(browser.active_pane_id())?;
    let slots: Vec<(Option<usize>, ToolbarItem)> = browser
        .user_config()
        .toolbars
        .items(ToolbarBar::Bottom)
        .iter()
        .cloned()
        .enumerate()
        .map(|(index, item)| (Some(index), item))
        .collect();
    let rows = browser.bottom_toolbar_rows();
    let strips = rows.iter().enumerate().map(|(strip, row)| {
        container(bar_strip(
            browser,
            pane,
            BarRow {
                bar: ToolbarBar::Bottom,
                strip: strip as u8,
                items: row,
            },
            bottom_look(),
            &slots,
        ))
        .height(Length::Fixed(BOTTOM_ROW_HEIGHT))
        .align_y(Vertical::Center)
        .into()
    });
    let body_height = height - DIVIDER_LINE_HEIGHT;
    let content: Element<'_, Message> = container(Column::with_children(strips))
        .width(Length::Fill)
        .height(Length::Fixed(body_height))
        .padding(iced::Padding {
            left: PANEL_HORIZONTAL_PADDING,
            right: BOTTOM_BAR_PADDING_RIGHT,
            ..iced::Padding::default()
        })
        .align_y(Vertical::Center)
        .style(content_background_style)
        .into();
    // 终端展开时底部条是抽屉的拉手：按在空白处上下拖调终端高度（项都在上层，自己接按下）。
    // 编辑工具栏时不当拉手。
    let body = if browser.terminal_panel.is_expanded() && browser.toolbar_editing.is_none() {
        stack![
            // 叠层的大小取自最底下这一层：它要和底部条一样高，填满的话抽屉会占掉半个窗口。
            mouse_area(
                space::Space::new()
                    .width(Length::Fill)
                    .height(Length::Fixed(body_height))
            )
            .on_press(Message::TerminalPanel(
                TerminalPanelMessage::PanelResizeDragStarted,
            ))
            .interaction(Interaction::ResizingVertically),
            content,
        ]
        .into()
    } else {
        content
    };
    Some(column![divider_line(), body].into())
}

fn bottom_look() -> StripLook {
    StripLook {
        metrics: BOTTOM_METRICS,
        run_height: BOTTOM_BUTTON_SIZE,
        track: None,
        overflow_button: bennu_theme::styles::transparent_button_style(),
        overflow_height: BOTTOM_BUTTON_SIZE,
        overflow_icon_size: BOTTOM_BUTTON_ICON_SIZE,
        // 底部条左右留的空不一样（左边和终端文字对齐），框往外补到离两边都一样远；
        // 上下没有多余的地方，往里收一点，别贴着分隔线和窗口底边。
        frame_outset: iced::Padding {
            top: -EDITING_FRAME_MARGIN,
            bottom: -EDITING_FRAME_MARGIN,
            left: PANEL_HORIZONTAL_PADDING - EDITING_FRAME_MARGIN,
            right: BOTTOM_BAR_PADDING_RIGHT - EDITING_FRAME_MARGIN,
        },
    }
}

/// 底部条上的按钮：透明方块，只有图标；开着的图标用强调色。
pub(super) fn bottom_button<'a>(press: ToolbarPress) -> Element<'a, Message> {
    let tone = match press.state {
        ToolbarButtonState::Ready => IconTone::Normal,
        ToolbarButtonState::Lit => IconTone::Selected,
        ToolbarButtonState::Unavailable => IconTone::Muted,
    };
    let icon = super::toolbar::glyph(press.icon, tone, BOTTOM_BUTTON_ICON_SIZE);
    let entry = button(container(icon).center(Length::Fill))
        .width(Length::Fixed(BOTTOM_BUTTON_SIZE))
        .padding(0)
        .height(Length::Fixed(BOTTOM_BUTTON_SIZE))
        .style(bennu_theme::styles::transparent_button_style());
    match press.state {
        ToolbarButtonState::Unavailable => entry.into(),
        ToolbarButtonState::Ready | ToolbarButtonState::Lit => entry.on_press(press.message).into(),
    }
}

/// 选中统计：每窗格 = 选中统计（📁 数量、📄 数量 · 选中大小）加 " / 目录文件总大小"；没选中
/// 只显总大小；大小没加载完显 "-"。组尾是幽灵开关：当前目录隐藏条目数，点了切换「显示隐藏
/// 文件」。多窗格并排，竖线隔开。
pub(super) fn selection_summary(browser: &FileBrowser) -> Element<'static, Message> {
    let hidden_files_visible = browser.options.include_hidden;
    let mut strip = row![].spacing(18).align_y(Vertical::Center);
    for (index, entry) in browser.pane_status_strip_entries().into_iter().enumerate() {
        if index > 0 {
            strip = strip.push(
                container(space::Space::new())
                    .width(Length::Fixed(DIVIDER_LINE_HEIGHT))
                    .height(Length::Fixed(14.0))
                    .style(divider_line_style),
            );
        }
        let mut group = row![].spacing(GROUP_SPACING).align_y(Vertical::Center);
        if let Some(selection) = entry.selection {
            if selection.directory_count > 0 {
                group = group
                    .push(
                        IconSymbol::Folder
                            .view(SUMMARY_ICON_SIZE)
                            .style(crate::appearance::icon_svg_style()),
                    )
                    .push(text(selection.directory_count.to_string()).size(SUMMARY_TEXT_SIZE));
            }
            if selection.file_count > 0 {
                group = group.push(
                    IconSymbol::File
                        .view(SUMMARY_ICON_SIZE)
                        .style(crate::appearance::icon_svg_style()),
                );
            }
        }
        let total_text = entry
            .visible_files_total_size_bytes
            .map(crate::formatting::format_file_size)
            .unwrap_or_else(|| "-".to_owned());
        // 大小段呈"选中大小 / 总大小"；无选中只显总大小。
        let size_text = match entry.selection {
            Some(selection) if selection.file_count > 0 => format!(
                "{} · {} / {}",
                selection.file_count,
                crate::formatting::format_file_size(selection.file_total_bytes),
                total_text
            ),
            Some(selection) => format!(
                "{} / {}",
                crate::formatting::format_file_size(selection.file_total_bytes),
                total_text
            ),
            None => total_text,
        };
        group = group.push(text(size_text).size(SUMMARY_TEXT_SIZE));
        if let Some(hidden_count) = entry.hidden_entry_count {
            group = group.push(hidden_ghost_toggle(hidden_count, hidden_files_visible));
        }
        strip = strip.push(group);
    }
    strip.into()
}

/// 幽灵开关：幽灵图标 + 当前目录直属隐藏条目数（文件 + 文件夹）。隐藏内容显示中时幽灵被打叉；
/// 点击发与设置页相同的全局开关消息。
fn hidden_ghost_toggle(
    hidden_count: usize,
    hidden_files_visible: bool,
) -> Element<'static, Message> {
    let symbol = if hidden_files_visible {
        IconSymbol::GhostX
    } else {
        IconSymbol::Ghost
    };
    button(
        row![
            themed_icon(symbol, IconTone::Normal, SUMMARY_ICON_SIZE),
            text(hidden_count.to_string()).size(SUMMARY_TEXT_SIZE),
        ]
        .spacing(GROUP_SPACING)
        .align_y(Vertical::Center),
    )
    .on_press(Message::ShowHiddenFilesToggled)
    .padding(2.0)
    .style(bennu_theme::styles::transparent_button_style())
    .into()
}

fn divider_line() -> Element<'static, Message> {
    container(space::Space::new())
        .width(Length::Fill)
        .height(Length::Fixed(DIVIDER_LINE_HEIGHT))
        .style(divider_line_style)
        .into()
}

fn divider_line_style(theme: &Theme) -> container::Style {
    container::Style {
        background: Some(iced::Background::Color(
            crate::appearance::subtle_border_color(theme),
        )),
        ..container::Style::default()
    }
}

/// 与内容区（`app_content_style`）一样的底色。
fn content_background_style(theme: &Theme) -> container::Style {
    container::Style {
        background: Some(iced::Background::Color(theme.palette().background)),
        ..container::Style::default()
    }
}
