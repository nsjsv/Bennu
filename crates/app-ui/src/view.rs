mod about_settings;
mod action_editor;
mod action_editor_steps;
mod action_settings;
mod address_bar;
mod advanced_new_folder;
mod appearance_settings;
mod application_logs;
mod archive_creation;
mod archive_extraction;
mod archive_member_password;
mod encrypted_unlock;
mod admin_folder;
mod network_address;
mod network_neighborhood;
mod space_shortage;
mod auxiliary_window_layout;
mod batch_rename;
mod checksum;
mod color_scheme_picker;
mod context_menu_settings;
mod convert;
mod dialog;
mod file_context_menu;
mod file_view_settings;
mod floating_panels;
mod font_settings;
mod general_settings;
mod incoming_message_panel;
mod incoming_transfer_panel;
mod index_settings;
mod index_status_card;
pub(crate) mod keyboard_status;
mod link_receive;
mod local_send_address_form;
mod local_send_devices;
mod local_send_send_status;
mod local_send_tiles;
mod local_send_window;
mod network_connections;
mod network_settings;
mod option_controls;
mod pane_blank_area;
mod pane_waiting;
mod preview_panel;
mod preview_settings;
mod properties_window;
mod rendering_settings;
mod info_panel;
mod info_panel_text;
mod folder_tree_panel;
mod quick_actions_panel;
mod task_log_panel;
mod property_text;
mod right_dock;
mod search_filter_bar;
mod search_panel;
mod search_settings;
mod settings_group;
mod settings_window;
mod shortcut_help;
mod shortcut_settings;
mod sidebar_panel;
mod super_box;
mod tab_bar;
mod open_with;
mod tag_editor;
pub(crate) mod tab_motion;
mod toolbar_controls;
mod transfer_conflict;
mod transfer_history;
pub(crate) mod transfer_qr;
mod transfer_settings;
pub(crate) mod transfer_task_row;
pub(crate) mod transfer_window;
mod trash_warning;
mod window_chrome;
mod window_control_settings;

pub(crate) use sidebar_panel::{SIDEBAR_ROW_HEIGHT, SIDEBAR_ROW_SPACING};
pub(crate) use window_chrome::{main_toolbar_height, window_shell};

pub(crate) use address_bar::address_input_id;
pub(crate) use info_panel_text::{info_panel_text, InfoPanelText};
pub(crate) use local_send_window::{local_send_header, view_local_send_window};
pub(crate) use pane_blank_area::pane_blank_area;
pub(crate) use pane_waiting::pane_waiting;
pub(crate) use preview_panel::{view_docked_preview, view_preview_window};
pub(crate) use properties_window::view_properties_window;
pub(crate) use search_panel::search_input_id;
pub(crate) use settings_window::view_settings_window;
pub(crate) use super_box::super_box_output_columns;
pub(crate) use transfer_window::view_transfer_window;

use std::path::Path;

use iced::alignment::Vertical;
use iced::widget::{container, image, mouse_area, row, Column, Row, Space, Stack, Svg};
use iced::{Alignment, Element, Length, Point, Theme};

use crate::app::panes::BrowserPaneView;
use crate::app::smooth_scroll::smooth_scroll_id;
use crate::app::FileBrowser;
use crate::appearance::{
    app_content_style, column_resize_divider_style, context_menu_style,
    faded_drag_preview_label_style, faded_drag_preview_pill_style, tab_split_overlay_style,
};
use crate::file_drag_hit_test_bounds::FileDragHitTestMarker;
use crate::file_drag_hit_test_marker::track_file_drag_hit_test_marker;
use crate::file_entry_view::DragEntryIcon;
use bennu_preview::entry_icons::EntryIcon;
use crate::floating_surface::{
    dismissable_blocking_floating_surface, floating_surface, modal_floating_surface,
    replaceable_context_menu_floating_surface, FloatingArea, FloatingContent, FloatingPlacement,
};
use crate::formatting::format_middle_ellipsized_text;
use crate::icon_grid_view::icon_grid_view;
use crate::list_view::list_browser_view;
use crate::model::{
    BrowserLocation, BrowserPaneId, BrowserPaneLayout, BrowserViewMode, Message, ScrollbarRegion,
    SplitAxis,
};
use crate::operation_queue_view::{
    operation_queue_indicator, operation_queue_panel, OPERATION_QUEUE_INDICATOR_BOTTOM,
    OPERATION_QUEUE_INDICATOR_RIGHT, OPERATION_QUEUE_PANEL_BOTTOM,
};
use crate::selection_marquee::selection_marquee_layer;
use crate::three_column_view::column_browser_view;
use bennu_preview::panel_text::readable_text;
use bennu_theme::controls::{full_name_bubble, tooltip};
use bennu_theme::icons::IconSymbol;

use self::network_connections::network_connection_editor_panel;
// 图标色调词汇已下沉 bennu-theme（主程序与 portal 同源）；这里重导出
// 保持 view 子模块 `use super::{…}` 调用点不变。
use address_bar::address_bar;
use advanced_new_folder::advanced_new_folder_panel;
use archive_creation::archive_creation_panel;
use archive_extraction::archive_extraction_panel;
use archive_member_password::archive_member_password_panel;
use encrypted_unlock::encrypted_unlock_panel;
use network_address::network_address_panel;
use space_shortage::space_shortage_panel;
use batch_rename::batch_rename_panel;
use bennu_preview::window_shell::{single_window, split_window, HeaderBar, SplitPane};
pub(super) use bennu_theme::icons::{icon_tone_style, themed_icon, IconTone};
use bennu_theme::typography::CAPTION_SIZE;
use checksum::checksum_panel;
use convert::convert_panel;
use floating_panels::{
    context_menu_panel, destructive_action_confirmation_panel, error_notification_panel,
    file_drop_operation_panel,
};
use incoming_message_panel::incoming_message_panel;
use incoming_transfer_panel::incoming_transfer_confirmation_panel;
use open_with::open_with_panel;
use rendering_settings::restart_notice_panel;
use right_dock::right_dock;
use search_filter_bar::search_filter_bar;
use search_panel::search_input_panel;
use sidebar_panel::{sidebar_body, sidebar_settings_button};
use tab_bar::tab_bar;
use toolbar_controls::{
    navigation_button_group, right_preview_panel_toggle_button, view_mode_button_group,
};
use transfer_conflict::transfer_conflict_panel;
use window_chrome::{pane_navigation_layout, PaneNavigationLayout};

const TOOLBAR_ICON_SIZE: f32 = 16.0;
const VIEW_MODE_ICON_SIZE: f32 = 16.0;
const TAB_ICON_SIZE: f32 = 14.0;
const TAB_CLOSE_ICON_SIZE: f32 = 12.0;
const TAB_CLOSE_SLOT_WIDTH: f32 = 22.0;
const TAB_BAR_EXPANDED_HEIGHT: f32 = 34.0;
const TAB_FILL_PORTION: u16 = 1000;
const TAB_DRAG_PREVIEW_WIDTH: f32 = 220.0;
pub(super) const MENU_ICON_SIZE: f32 = 16.0;
const TAB_LABEL_MAX_CHARS: usize = 24;
const ERROR_NOTIFICATION_CONTENT_OFFSET_X: f32 = 18.0;
const ERROR_NOTIFICATION_FLOAT_Y: f32 = 18.0;
const NOTIFICATION_STACK_SPACING: f32 = 10.0;
const DRAG_PREVIEW_OFFSET_X: f32 = 14.0;
const DRAG_PREVIEW_OFFSET_Y: f32 = 14.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BrowserFloatingInput {
    Plain,
    Modal,
    DismissibleBlocking,
    ContextMenuReplacement,
}

impl BrowserFloatingInput {
    fn with_additional_panel(self, next: Self) -> Self {
        match (self, next) {
            (Self::Modal, _) | (_, Self::Modal) => Self::Modal,
            (Self::DismissibleBlocking, _) | (_, Self::DismissibleBlocking) => {
                Self::DismissibleBlocking
            }
            (Self::ContextMenuReplacement, _) | (_, Self::ContextMenuReplacement) => {
                Self::ContextMenuReplacement
            }
            (Self::Plain, Self::Plain) => Self::Plain,
        }
    }
}

pub(crate) fn rename_input_id() -> iced::widget::Id {
    iced::widget::Id::new("rename-input")
}

/// 行内重命名输入框：重名或非法名的原因浮在输入框下方，不挤占行高。
/// 三种视图的输入框尺寸各不相同，由调用方构造后交进来。
pub(crate) fn rename_field<'a>(
    input: impl Into<Element<'a, Message>>,
    hint: Option<file_operations::RenameRejection>,
    language: crate::config::UiLanguage,
) -> Element<'a, Message> {
    let popup = hint.map(|reason| {
        container(iced::widget::text(reason.message(language)))
            .padding([5, 8])
            .style(crate::appearance::rename_hint_style)
            .into()
    });
    bennu_theme::anchored_popup::anchored_popup(input, popup)
}

pub(crate) fn batch_rename_preview_name_input_id(path: &Path) -> iced::widget::Id {
    iced::widget::Id::from(format!("batch-rename-preview-name-{}", path.display()))
}

pub(crate) fn column_browser_scroll_id(pane_id: BrowserPaneId) -> iced::widget::Id {
    smooth_scroll_id(&ScrollbarRegion::ColumnBrowser(pane_id))
}

pub(super) fn auxiliary_window_message(message: String) -> Element<'static, Message> {
    container(readable_text(message))
        .padding(18)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(app_content_style)
        .into()
}

/// 悬浮面板安全区:顶部让出工具栏行,底部让出终端抽屉(收起窄条或
/// 展开面板)。面板限尺寸与定位都发生在这个区域里,窗口缩小时不再
/// 压住工具栏与底部条的常驻按钮。
fn floating_area(browser: &FileBrowser) -> FloatingArea {
    FloatingArea {
        top: main_toolbar_height(browser.main_content_width()),
        bottom: crate::terminal_panel::view::terminal_panel_area_height(browser),
    }
}

pub(crate) fn view_browser(browser: &FileBrowser) -> Element<'_, Message> {
    // 侧栏贴左边从顶到底（侧栏顶栏只放设置按钮）；内容顶栏就是工具栏；预览面板按需
    // 挂在窗格右边；终端抽屉在内容区底部。
    let mut pane_row = Row::new().push(
        container(panes_view(browser))
            .width(Length::Fill)
            .height(Length::Fill),
    );
    if browser.right_dock.layout().is_visible() {
        pane_row = pane_row.push(right_dock(browser));
    }
    let content_body = iced::widget::column![
        pane_row.width(Length::Fill).height(Length::Fill),
        crate::terminal_panel::view::terminal_panel_area(browser),
    ]
    .width(Length::Fill)
    .height(Length::Fill);

    let shell = window_shell(browser, browser.main_window_id());
    let toolbar_height = main_toolbar_height(browser.main_content_width());
    let content = if browser.sidebar_visible() {
        split_window(
            SplitPane {
                header: HeaderBar::new()
                    .end(sidebar_settings_button())
                    .height(toolbar_height),
                body: sidebar_body(browser),
            },
            SplitPane {
                header: main_toolbar(browser).height(toolbar_height),
                body: content_body.into(),
            },
            browser.sidebar_layout_width(),
            &shell,
        )
    } else {
        // 侧栏藏起来后，它顶栏上的设置按钮挪到主工具栏末尾，窗口按钮两侧都进主工具栏。
        single_window(
            main_toolbar(browser)
                .end(sidebar_settings_button())
                .height(toolbar_height),
            content_body,
            &shell,
        )
    };

    let mut floating = Vec::new();
    let mut floating_input = BrowserFloatingInput::Plain;
    if let Some(confirmation) = &browser.destructive_action_confirmation {
        floating_input = BrowserFloatingInput::Modal;
        floating.push(FloatingContent {
            element: destructive_action_confirmation_panel(confirmation),
            placement: FloatingPlacement::Center,
            captures_pointer: true,
        });
    } else if let Some(incoming) = &browser.incoming_transfer {
        // 接收确认是阻塞 Modal：优先于一切非 Modal 浮层，不与菜单/建议共存。
        floating_input = BrowserFloatingInput::Modal;
        floating.push(FloatingContent {
            element: incoming_transfer_confirmation_panel(
                incoming,
                browser.user_config().file_icon_style,
            ),
            placement: FloatingPlacement::Center,
            captures_pointer: true,
        });
    } else if let Some(message) = browser.incoming_messages.front() {
        // 收到的文字排在接收确认之后：确认有 30 秒时限，先处理。
        floating_input = BrowserFloatingInput::Modal;
        floating.push(FloatingContent {
            element: incoming_message_panel(message, browser.incoming_messages.len() - 1),
            placement: FloatingPlacement::Center,
            captures_pointer: true,
        });
    } else if let Some(prompt) = &browser.admin_open_prompt {
        floating_input = BrowserFloatingInput::Modal;
        floating.push(FloatingContent {
            element: admin_folder::admin_open_prompt_panel(prompt),
            placement: FloatingPlacement::Center,
            captures_pointer: true,
        });
    } else if let Some(file_drop_prompt) = &browser.file_drop_prompt {
        floating_input = BrowserFloatingInput::Modal;
        floating.push(FloatingContent {
            element: file_drop_operation_panel(file_drop_prompt),
            placement: FloatingPlacement::Center,
            captures_pointer: true,
        });
    } else if let Some(conflict) = &browser.transfer_conflict {
        floating_input = BrowserFloatingInput::Modal;
        floating.push(FloatingContent {
            element: transfer_conflict_panel(
                conflict,
                &browser.thumbnail_cache,
                browser.user_config().file_icon_style,
            ),
            placement: FloatingPlacement::Center,
            captures_pointer: true,
        });
    } else if let Some(archive_extraction) = &browser.archive_extraction {
        floating_input = BrowserFloatingInput::Modal;
        floating.push(FloatingContent {
            element: archive_extraction_panel(archive_extraction),
            placement: FloatingPlacement::Center,
            captures_pointer: true,
        });
    } else if let Some(member_password) = &browser.archive_member_password {
        // 与整包解压弹窗同一层级的模态:二者互斥,入口处已清理对方。
        floating_input = BrowserFloatingInput::Modal;
        floating.push(FloatingContent {
            element: archive_member_password_panel(member_password),
            placement: FloatingPlacement::Center,
            captures_pointer: true,
        });
    } else if let Some(open) = &browser.network_address {
        floating_input = BrowserFloatingInput::Modal;
        floating.push(FloatingContent {
            element: network_address_panel(open),
            placement: FloatingPlacement::Center,
            captures_pointer: true,
        });
    } else if let Some(prompt) = browser.space_shortage.front() {
        floating_input = BrowserFloatingInput::Modal;
        floating.push(FloatingContent {
            element: space_shortage_panel(prompt),
            placement: FloatingPlacement::Center,
            captures_pointer: true,
        });
    } else if let Some(unlock) = &browser.encrypted_unlock {
        floating_input = BrowserFloatingInput::Modal;
        floating.push(FloatingContent {
            element: encrypted_unlock_panel(unlock),
            placement: FloatingPlacement::Center,
            captures_pointer: true,
        });
    } else if let Some(batch_rename) = &browser.batch_rename {
        floating_input = BrowserFloatingInput::Modal;
        floating.push(FloatingContent {
            element: batch_rename_panel(batch_rename),
            placement: FloatingPlacement::Center,
            captures_pointer: true,
        });
    } else if let Some(editor) = &browser.tag_editor {
        floating_input = BrowserFloatingInput::Modal;
        floating.push(FloatingContent {
            element: tag_editor::tag_editor_panel(editor),
            placement: FloatingPlacement::Center,
            captures_pointer: true,
        });
    } else if let Some(advanced_new_folder) = &browser.advanced_new_folder {
        floating_input = BrowserFloatingInput::Modal;
        floating.push(FloatingContent {
            element: advanced_new_folder_panel(advanced_new_folder),
            placement: FloatingPlacement::Center,
            captures_pointer: true,
        });
    } else if let Some(editor) = &browser.network_connection_editor {
        floating_input = BrowserFloatingInput::Modal;
        floating.push(FloatingContent {
            element: network_connection_editor_panel(editor),
            placement: FloatingPlacement::Center,
            captures_pointer: true,
        });
    } else if browser
        .file_drag
        .as_ref()
        .is_some_and(|drag| drag.is_dragging())
    {
        // 动作胶囊不能嵌在自绘预览分支里:原生拖放交接后 iced 预览退场,
        // 预览返回 None 会把"移动/复制/连接"提示一起短路掉。
        if let Some((drag_preview, drag_preview_placement)) = drag_preview_panel(browser) {
            floating.push(FloatingContent {
                element: drag_preview,
                placement: drag_preview_placement,
                captures_pointer: false,
            });
        }
        if let Some(action_capsule) = file_drag_action_capsule_panel(browser) {
            floating.push(FloatingContent {
                element: action_capsule,
                // 合成器拖拽位图从光标向右下铺开,且作为独立 surface 永远
                // 盖在窗口之上,窗口内元素盖不过它;胶囊钉在光标左上(位图
                // 从不占据的象限)才真正可见。与聚合行同一锚定约定。
                placement: FloatingPlacement::AnchorBottomRight {
                    anchor: browser.cursor_or_origin(),
                },
                captures_pointer: false,
            });
        }
    } else if let Some(archive_creation) = &browser.archive_creation {
        floating_input = BrowserFloatingInput::DismissibleBlocking;
        floating.push(FloatingContent {
            element: archive_creation_panel(archive_creation),
            placement: FloatingPlacement::Center,
            captures_pointer: true,
        });
    } else if let Some(convert) = &browser.convert {
        floating_input = BrowserFloatingInput::DismissibleBlocking;
        floating.push(FloatingContent {
            element: convert_panel(convert),
            placement: FloatingPlacement::Center,
            captures_pointer: true,
        });
    } else if let Some(checksum) = &browser.checksum {
        floating_input = BrowserFloatingInput::DismissibleBlocking;
        floating.push(FloatingContent {
            element: checksum_panel(checksum),
            placement: FloatingPlacement::Center,
            captures_pointer: true,
        });
    } else if let Some(context_menu) = browser
        .context_menu
        .as_ref()
        .filter(|menu| !matches!(menu, crate::model::ContextMenuState::FileOperation(_)))
    {
        floating_input = BrowserFloatingInput::ContextMenuReplacement;
        let panels = context_menu_panel(
            context_menu,
            browser.keyboard_modifiers,
            browser.user_config(),
            &browser.action_library,
        );
        // 主菜单只按自身尺寸做 At 钳制,子菜单展开收起永不挤动它;
        // 子菜单后 push,翻转重叠时绘制在主菜单之上且事件先达。
        let root_index = floating.len();
        floating.push(FloatingContent {
            element: panels.root,
            placement: FloatingPlacement::At(context_menu.position()),
            captures_pointer: true,
        });
        if let Some((submenu, top)) = panels.submenu {
            floating.push(FloatingContent {
                element: submenu,
                placement: FloatingPlacement::BesideParent {
                    parent: root_index,
                    top,
                },
                captures_pointer: true,
            });
        }
    } else if let Some(open_with) = &browser.open_with {
        floating_input = BrowserFloatingInput::DismissibleBlocking;
        floating.push(FloatingContent {
            element: open_with_panel(open_with),
            placement: FloatingPlacement::Center,
            captures_pointer: true,
        });
    } else if let Some(super_box) = &browser.super_box {
        floating_input = BrowserFloatingInput::DismissibleBlocking;
        floating.push(FloatingContent {
            element: super_box::super_box_panel(browser, super_box),
            placement: FloatingPlacement::TopCenter {
                top: super_box::SUPER_BOX_TOP,
            },
            captures_pointer: true,
        });
    }

    if let Some(bounds) = browser.tab_split_overlay_bounds() {
        floating.push(FloatingContent {
            element: tab_split_overlay(bounds.width, bounds.height),
            placement: FloatingPlacement::Free(bounds.top_left),
            captures_pointer: true,
        });
    }

    if let Some(bounds) = browser.pane_drag_overlay_bounds() {
        floating.push(FloatingContent {
            element: tab_split_overlay(bounds.width, bounds.height),
            placement: FloatingPlacement::Free(bounds.top_left),
            captures_pointer: true,
        });
    }

    if let Some(tab_preview) = tab_drag_preview_panel(browser) {
        floating.push(FloatingContent {
            element: tab_preview,
            placement: FloatingPlacement::Free(drag_preview_position(browser.cursor_or_origin())),
            captures_pointer: true,
        });
    }

    if let Some(pane_preview) = pane_drag_preview_panel(browser) {
        floating.push(FloatingContent {
            element: pane_preview,
            placement: FloatingPlacement::Free(drag_preview_position(browser.cursor_or_origin())),
            captures_pointer: true,
        });
    }

    if let Some(directory) = browser.terminal_tab_drag_preview() {
        floating.push(FloatingContent {
            element: container(directory_title_content(directory))
                .padding([7, 10])
                .width(Length::Fixed(TAB_DRAG_PREVIEW_WIDTH))
                .style(context_menu_style)
                .into(),
            placement: FloatingPlacement::Free(drag_preview_position(browser.cursor_or_origin())),
            captures_pointer: true,
        });
    }

    // 报错条与重启提示同一列堆叠：按各自实际高度排，报错换行也不会叠住下一条。
    let notices: Vec<Element<'_, Message>> = [
        browser
            .current_error_notification()
            .map(|(error, generation)| error_notification_panel(error, generation)),
        browser.restart_notice_visible.then(restart_notice_panel),
    ]
    .into_iter()
    .flatten()
    .collect();
    if !notices.is_empty() {
        floating.push(FloatingContent {
            element: Column::with_children(notices)
                .spacing(NOTIFICATION_STACK_SPACING)
                .into(),
            placement: FloatingPlacement::At(iced::Point::new(
                browser.sidebar_layout_width() + ERROR_NOTIFICATION_CONTENT_OFFSET_X,
                ERROR_NOTIFICATION_FLOAT_Y,
            )),
            captures_pointer: true,
        });
    }

    if browser.shortcut_help_open {
        floating_input =
            floating_input.with_additional_panel(BrowserFloatingInput::DismissibleBlocking);
        floating.push(FloatingContent {
            element: shortcut_help::shortcut_help_panel(browser),
            placement: FloatingPlacement::Center,
            captures_pointer: true,
        });
    }

    if browser.operation_queue.is_panel_open() {
        floating_input =
            floating_input.with_additional_panel(BrowserFloatingInput::DismissibleBlocking);
        floating.push(FloatingContent {
            element: operation_queue_panel(
                &browser.operation_queue,
                &browser.transfer_tasks,
                &browser.action_runs,
                browser.operation_progress_animation_frame,
            ),
            placement: FloatingPlacement::BottomLeft {
                left: browser.sidebar_layout_width() + 12.0,
                bottom: OPERATION_QUEUE_PANEL_BOTTOM,
            },
            captures_pointer: true,
        });
    }

    // 任务行的菜单放在任务列表之后：从弹出的任务列表里右键时，菜单得盖在列表上面。
    if let Some(menu @ crate::model::ContextMenuState::FileOperation(_)) = &browser.context_menu {
        floating_input =
            floating_input.with_additional_panel(BrowserFloatingInput::ContextMenuReplacement);
        let panels = context_menu_panel(
            menu,
            browser.keyboard_modifiers,
            browser.user_config(),
            &browser.action_library,
        );
        floating.push(FloatingContent {
            element: panels.root,
            placement: FloatingPlacement::At(menu.position()),
            captures_pointer: true,
        });
    }

    // 任务面板显示着时进度在面板里看得到，右下角的圆钮多余。
    let task_log_shown = browser
        .right_dock
        .layout()
        .shows(crate::right_dock::DockPanel::TaskLog);
    if let Some(indicator) = operation_queue_indicator(
        &browser.operation_queue,
        &browser.transfer_tasks,
        browser.operation_progress_animation_frame,
        &browser.color_scheme_roles(browser.user_config().color_scheme),
    )
    .filter(|_| !task_log_shown)
    {
        // 平时在侧栏右下角；侧栏藏起来时放到内容区左下角、底栏（或展开的终端）上面，
        // 不压住底栏的统计和终端按钮。
        let placement = if browser.sidebar_visible() {
            FloatingPlacement::BottomRightInArea {
                area_width: browser.sidebar_layout_width(),
                right: OPERATION_QUEUE_INDICATOR_RIGHT,
                bottom: OPERATION_QUEUE_INDICATOR_BOTTOM,
            }
        } else {
            FloatingPlacement::BottomLeft {
                left: OPERATION_QUEUE_INDICATOR_RIGHT,
                bottom: crate::terminal_panel::view::terminal_panel_area_height(browser)
                    + OPERATION_QUEUE_INDICATOR_BOTTOM,
            }
        };
        floating.push(FloatingContent {
            element: indicator,
            placement,
            captures_pointer: true,
        });
    }

    let browser_surface = match floating_input {
        BrowserFloatingInput::Plain => floating_surface(content, floating, floating_area(browser)),
        BrowserFloatingInput::Modal => {
            modal_floating_surface(content, floating, floating_area(browser))
        }
        BrowserFloatingInput::DismissibleBlocking => dismissable_blocking_floating_surface(
            content,
            floating,
            Message::DismissFloating,
            floating_area(browser),
        ),
        BrowserFloatingInput::ContextMenuReplacement => replaceable_context_menu_floating_surface(
            content,
            floating,
            Message::DismissFloating,
            floating_area(browser),
        ),
    };
    browser_surface
}

fn panes_view(browser: &FileBrowser) -> Element<'_, Message> {
    match browser.pane_layout {
        BrowserPaneLayout::Single { active } => pane_view(browser, active),
        BrowserPaneLayout::Split {
            axis,
            first,
            second,
            ..
        } => {
            let (first_portion, second_portion) = browser
                .pane_layout
                .effective_split_portions(browser.split_axis_extent(axis));
            let divider = split_resize_divider(axis);
            match axis {
                SplitAxis::Horizontal => Row::new()
                    .spacing(0)
                    .push(
                        container(pane_view(browser, first))
                            .width(Length::FillPortion(first_portion)),
                    )
                    .push(divider)
                    .push(
                        container(pane_view(browser, second))
                            .width(Length::FillPortion(second_portion)),
                    )
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .into(),
                SplitAxis::Vertical => Column::new()
                    .spacing(0)
                    .push(
                        container(pane_view(browser, first))
                            .height(Length::FillPortion(first_portion)),
                    )
                    .push(divider)
                    .push(
                        container(pane_view(browser, second))
                            .height(Length::FillPortion(second_portion)),
                    )
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .into(),
            }
        }
    }
}

fn split_resize_divider(axis: SplitAxis) -> Element<'static, Message> {
    let line: Element<'static, Message> = match axis {
        SplitAxis::Horizontal => container(Space::new().width(Length::Fixed(1.0)))
            .height(Length::Fill)
            .style(column_resize_divider_style)
            .into(),
        SplitAxis::Vertical => container(Space::new().height(Length::Fixed(1.0)))
            .width(Length::Fill)
            .style(column_resize_divider_style)
            .into(),
    };
    let divider: Element<'static, Message> = match axis {
        SplitAxis::Horizontal => Row::new()
            .push(Space::new().width(Length::Fill))
            .push(line)
            .push(Space::new().width(Length::Fill))
            .width(Length::Fixed(crate::model::SPLIT_DIVIDER_WIDTH))
            .height(Length::Fill)
            .into(),
        SplitAxis::Vertical => Column::new()
            .push(Space::new().height(Length::Fill))
            .push(line)
            .push(Space::new().height(Length::Fill))
            .width(Length::Fill)
            .height(Length::Fixed(crate::model::SPLIT_DIVIDER_WIDTH))
            .into(),
    };
    mouse_area(divider)
        .on_press(Message::SplitResizeStarted)
        .on_release(Message::DragSelectionFinished)
        .interaction(match axis {
            SplitAxis::Horizontal => iced::mouse::Interaction::ResizingHorizontally,
            SplitAxis::Vertical => iced::mouse::Interaction::ResizingVertically,
        })
        .into()
}

/// 全窗工具栏顶栏:窗口控制居两端,导航/地址栏/搜索/视图切换/预览
/// 开关取自活动窗格。集成导航布局时整条是窗口拖拽区;独立标题栏
/// 布局时控制归标题栏,顶栏只承载工具栏本体。
/// 内容顶栏就是工具栏：属于活动窗格。
fn main_toolbar(browser: &FileBrowser) -> HeaderBar<'_, Message> {
    match browser.pane_view(browser.active_pane_id()) {
        Some(pane) => pane_navigation_header(browser, pane),
        None => HeaderBar::new(),
    }
}

fn pane_view(browser: &FileBrowser, pane_id: BrowserPaneId) -> Element<'_, Message> {
    let Some(pane) = browser.pane_view(pane_id) else {
        return Space::new().width(Length::Fill).height(Length::Fill).into();
    };
    // 工具栏已上移为全窗顶栏,窗格本体从 tab 条/内容开始。
    let mut main_content = Column::new().spacing(0);
    if pane.tab_bar_should_occupy_layout() {
        main_content = main_content.push(tab_bar(browser, pane));
    }

    if *pane.location == BrowserLocation::Trash {
        if let Some(warning_panel) = trash_warning::trash_warning_panel(browser) {
            main_content = main_content.push(warning_panel);
        }
    }

    let marquee = (pane_id == browser.active_pane_id())
        .then_some(browser.selection_marquee.as_ref())
        .flatten();
    let file_content = selection_marquee_layer(browser_content_view(browser, pane), marquee);
    let pane_content = main_content
        .push(file_content)
        .width(Length::Fill)
        .height(Length::Fill);

    mouse_area(pane_content)
        .on_enter(Message::PaneCursorEntered(pane_id))
        .on_exit(Message::PaneCursorExited(pane_id))
        .into()
}

fn pane_navigation_header<'a>(
    browser: &'a FileBrowser,
    pane: BrowserPaneView<'a>,
) -> HeaderBar<'a, Message> {
    match pane_navigation_layout(browser.main_content_width()) {
        PaneNavigationLayout::SingleRow => HeaderBar::new().center(
            Row::new()
                .spacing(8)
                .align_y(Alignment::Center)
                .push(navigation_button_group(pane.id))
                .push(address_bar(browser, pane))
                .push(search_input_panel(browser))
                .push(view_mode_button_group(pane))
                .push(right_preview_panel_toggle_button(
                    browser.right_dock.layout().is_visible(),
                ))
                .width(Length::Fill),
        ),
        // 两行各放一半：按钮和窗口按钮一行；地址栏和搜索框一行，从窗口按钮下面横穿过去，
        // 窄内容栏里最需要宽度的就是它们。
        PaneNavigationLayout::StackedRows => HeaderBar::new()
            .center(
                Row::new()
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .push(navigation_button_group(pane.id))
                    .push(Space::new().width(Length::Fill))
                    .push(view_mode_button_group(pane))
                    .push(right_preview_panel_toggle_button(
                        browser.right_dock.layout().is_visible(),
                    ))
                    .width(Length::Fill),
            )
            .below(
                Row::new()
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .push(address_bar(browser, pane))
                    .push(search_input_panel(browser))
                    .width(Length::Fill),
            ),
    }
}

fn browser_content_view<'a>(
    browser: &'a FileBrowser,
    pane: BrowserPaneView<'a>,
) -> Element<'a, Message> {
    if let Some(place) = pane.location.network_neighborhood() {
        return network_neighborhood::network_neighborhood_view(browser, place);
    }
    if let Some(reason) = pane.read_failure {
        return admin_folder::read_failure_view(reason);
    }
    if let Some(directory) = pane.location.administrator_directory() {
        return Column::new()
            .push(admin_folder::administrator_notice(directory))
            .push(directory_content_view(browser, pane))
            .width(Length::Fill)
            .height(Length::Fill)
            .into();
    }
    if let Some(search) = pane.location.search() {
        return Column::new()
            .push(search_filter_bar(browser, search, pane.entries.len()))
            .push(directory_content_view(browser, pane))
            .width(Length::Fill)
            .height(Length::Fill)
            .into();
    }
    directory_content_view(browser, pane)
}

/// 列表、网格或分栏；搜索结果与回收站也走这里（分栏只给目录）。
fn directory_content_view<'a>(
    browser: &'a FileBrowser,
    pane: BrowserPaneView<'a>,
) -> Element<'a, Message> {
    let drop_marker = match (pane.current_directory(), pane.location.administrator_directory()) {
        (Some(directory), _) => FileDragHitTestMarker::DirectoryTarget {
            pane_id: pane.id,
            directory: directory.to_path_buf(),
        },
        (None, Some(directory)) => FileDragHitTestMarker::AdministratorDirectoryTarget {
            directory: directory.to_path_buf(),
        },
        (None, None) => FileDragHitTestMarker::BlockedDirectoryTarget { pane_id: pane.id },
    };
    match (pane.view_mode, pane.current_directory()) {
        (BrowserViewMode::Columns, Some(directory)) => {
            column_browser_view(browser, pane, directory)
        }
        // 分栏沿目录链展开；不是目录的位置按列表显示。
        (BrowserViewMode::Columns | BrowserViewMode::List, _) => {
            track_file_drag_hit_test_marker(list_browser_view(browser, pane), drop_marker)
        }
        (BrowserViewMode::Icons, _) => {
            track_file_drag_hit_test_marker(icon_grid_view(browser, pane), drop_marker)
        }
    }
}

fn tab_split_overlay(width: f32, height: f32) -> Element<'static, Message> {
    container(Space::new().width(Length::Fill).height(Length::Fill))
        .width(Length::Fixed(width))
        .height(Length::Fixed(height))
        .style(tab_split_overlay_style)
        .into()
}

fn drag_preview_position(cursor_position: Point) -> Point {
    Point::new(
        cursor_position.x + DRAG_PREVIEW_OFFSET_X,
        cursor_position.y + DRAG_PREVIEW_OFFSET_Y,
    )
}

// 拖拽预览:提起的选中条目按按下瞬间的相对位置围绕光标排布,
// 离光标越远越淡。最大半径与拖出软件的 Wayland 位图上限一致。
const DRAG_PREVIEW_FADE_RADIUS: f32 = 256.0;
// 此距离内不参与淡出,核心组保持全浓。
const DRAG_PREVIEW_FADE_SOLID_DISTANCE: f32 = 96.0;
const DRAG_PREVIEW_MAX_TILES: usize = 128;
const DRAG_PREVIEW_TILE_SIZE: f32 = 24.0;
const DRAG_PREVIEW_LABEL_SIZE: f32 = CAPTION_SIZE;
const DRAG_PREVIEW_LABEL_WIDTH: f32 = 132.0;
const DRAG_PREVIEW_LABEL_MAX_CHARS: usize = 20;
// 条目行:24 图标 + 6 间距 + 132 文件名,全部裸露无背景。
const DRAG_PREVIEW_PILL_WIDTH: f32 = 162.0;
const DRAG_PREVIEW_PILL_HEIGHT: f32 = 24.0;
const DRAG_PREVIEW_SUMMARY_TEXT_SIZE: f32 = CAPTION_SIZE;

/// 返回预览浮层与其定位:提起条目组左上角对准最早出现的条目,使负
/// 偏移(按住条目右下时)也能完整显示;聚合行右下角钉在指针尖上,
/// 往指针左上展开,不挡指针也不被指针挡。
fn drag_preview_panel(browser: &FileBrowser) -> Option<(Element<'_, Message>, FloatingPlacement)> {
    let drag = browser.file_drag.as_ref()?;
    if !drag.displays_iced_drag_preview() || drag.preview_entries.is_empty() {
        return None;
    }
    // 出界判断必须用全部选中条目的包围盒:淡出半径外的条目虽不
    // 渲染,但它们代表着"屏幕铺不下"这件事本身。
    let offsets: Vec<iced::Vector> = drag
        .preview_entries
        .iter()
        .map(|entry| entry.offset)
        .collect();
    let origin_x = offsets
        .iter()
        .map(|offset| offset.x)
        .fold(0.0_f32, f32::min);
    let origin_y = offsets
        .iter()
        .map(|offset| offset.y)
        .fold(0.0_f32, f32::min);
    let stack_width = offsets
        .iter()
        .map(|offset| offset.x - origin_x)
        .fold(0.0_f32, f32::max)
        + DRAG_PREVIEW_PILL_WIDTH;
    let stack_height = offsets
        .iter()
        .map(|offset| offset.y - origin_y)
        .fold(0.0_f32, f32::max)
        + DRAG_PREVIEW_PILL_HEIGHT;
    let cursor = browser.cursor_or_origin();
    let stack_origin = Point::new(cursor.x + origin_x, cursor.y + origin_y);
    // 列表是虚拟化的,bounds 快照只覆盖屏幕上可见的行:选中数超过
    // 快照数就说明有选中内容在屏幕外。此时(或包围盒超出列表可视
    // 区——它比窗口小,上下还隔着工具栏等)屏幕已铺不下选中内容,
    // 收拢为一行总数文字,不再逐个铺开。
    let selection_overflows_screen =
        browser.drag_sources_len(&drag.sources) > drag.preview_entries.len();
    let overflows_viewport = match browser.file_drag_viewport {
        Some(viewport) => {
            let viewport_right = viewport.x + viewport.width;
            let viewport_bottom = viewport.y + viewport.height;
            stack_origin.x < viewport.x
                || stack_origin.y < viewport.y
                || stack_origin.x + stack_width > viewport_right
                || stack_origin.y + stack_height > viewport_bottom
        }
        // 视口快照未就绪:退回窗口边界判断。
        None => {
            stack_origin.x < 0.0
                || stack_origin.y < 0.0
                || stack_origin.x + stack_width > browser.main_window_width
                || stack_origin.y + stack_height > browser.main_window_height
        }
    };
    if selection_overflows_screen || overflows_viewport {
        let (folders, files) = browser.file_drag_group_counts();
        let summary = crate::wayland_drag_icon::file_drag_group_summary_text(folders, files);
        return Some((
            drag_preview_summary_row(&summary),
            FloatingPlacement::AnchorBottomRight {
                anchor: browser.cursor_or_origin(),
            },
        ));
    }
    let tiles: Vec<(iced::Vector, Element<'static, Message>)> = drag
        .preview_entries
        .iter()
        .filter_map(|entry| {
            let fade = drag_preview_fade(entry.offset)?;
            Some((
                entry.offset,
                drag_preview_entry_tile(browser, &entry.path, fade),
            ))
        })
        .take(DRAG_PREVIEW_MAX_TILES)
        .collect();
    let layers: Vec<Element<'static, Message>> = tiles
        .into_iter()
        .map(|(offset, tile)| drag_preview_tile_layer(offset, tile, origin_x, origin_y))
        .collect();
    // 浮层的可视范围按 Stack 的布局尺寸划定,不设尺寸就只盖住第一个
    // 胶囊,后续胶囊会被视口剔除;这里显式撑出覆盖全部胶囊的包围盒。
    let stack = Stack::with_children(layers)
        .width(Length::Fixed(stack_width))
        .height(Length::Fixed(stack_height));
    Some((stack.into(), FloatingPlacement::Free(stack_origin)))
}

/// 拖拽动作胶囊:整个拖拽期(应用内或原生拖放)跟随落点显示,文案由
/// file_drag_action_capsule_label 实时合成,底板与聚合行同款。
fn file_drag_action_capsule_panel(browser: &FileBrowser) -> Option<Element<'static, Message>> {
    let label = browser.file_drag_action_capsule_label()?;
    Some(drag_preview_summary_row(&label))
}

/// 聚合行:总数说明文字,文字胶囊底板与逐个条目同款。
fn drag_preview_summary_row(label: &str) -> Element<'static, Message> {
    container(
        readable_text(label.to_owned())
            .size(DRAG_PREVIEW_SUMMARY_TEXT_SIZE)
            .wrapping(iced::widget::text::Wrapping::None),
    )
    .padding([4, 6])
    .style(|theme| faded_drag_preview_pill_style(theme, 0.0))
    .into()
}

/// 离光标越远越淡:淡出半径线性,核心距离内保持全浓;超出半径不显示。
/// 返回的是"可见度"(1 = 全浓,0 = 消失)。
fn drag_preview_fade(offset: iced::Vector) -> Option<f32> {
    let distance = (offset.x * offset.x + offset.y * offset.y).sqrt();
    let visibility = (DRAG_PREVIEW_FADE_RADIUS - distance)
        / (DRAG_PREVIEW_FADE_RADIUS - DRAG_PREVIEW_FADE_SOLID_DISTANCE);
    (visibility > 0.0).then(|| visibility.clamp(0.0, 1.0))
}

/// 单个条目:内容缩略图(没有则退回文件类型图标)+ 文件名,全部
/// 裸露无背景,随淡出程度变淡。彩色文件图标和缩略图按"可见度"
/// (1 = 全浓)降不透明度;单色图标和坏链接的警告图标向背景混色,
/// faded_themed_icon 收的是"向背景混色量"(1 = 消失),传参时做
/// 1 - x 换算。
fn drag_preview_entry_tile(
    browser: &FileBrowser,
    path: &std::path::Path,
    fade: f32,
) -> Element<'static, Message> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("?");
    let label = format_middle_ellipsized_text(name, DRAG_PREVIEW_LABEL_MAX_CHARS);
    let leading: Element<'static, Message> = match browser.drag_preview_thumbnail(path) {
        Some(handle) => image(handle)
            .width(Length::Fixed(DRAG_PREVIEW_TILE_SIZE))
            .height(Length::Fixed(DRAG_PREVIEW_TILE_SIZE))
            .opacity(fade)
            .into(),
        None => match browser.file_drag_icon(path) {
            DragEntryIcon::Entry(EntryIcon::Colored(icon)) => {
                icon.view(DRAG_PREVIEW_TILE_SIZE).opacity(fade).into()
            }
            DragEntryIcon::Entry(EntryIcon::Monochrome(symbol)) => {
                faded_themed_icon(symbol, IconTone::Normal, DRAG_PREVIEW_TILE_SIZE, 1.0 - fade)
                    .into()
            }
            DragEntryIcon::BrokenLink => faded_themed_icon(
                IconSymbol::TriangleAlert,
                IconTone::Warning,
                DRAG_PREVIEW_TILE_SIZE,
                1.0 - fade,
            )
            .into(),
        },
    };
    row![
        leading,
        container(
            readable_text(label)
                .size(DRAG_PREVIEW_LABEL_SIZE)
                .width(Length::Fixed(DRAG_PREVIEW_LABEL_WIDTH))
                .wrapping(iced::widget::text::Wrapping::None),
        )
        .style(move |theme| faded_drag_preview_label_style(theme, 1.0 - fade)),
    ]
    .spacing(6)
    .align_y(Vertical::Center)
    .into()
}

/// iced 容器无法给内容负偏移,用占位空间把胶囊放到相对光标的
/// 目标位置;Stack 尺寸由占位与胶囊自身撑出。
fn drag_preview_tile_layer(
    offset: iced::Vector,
    tile: Element<'static, Message>,
    origin_x: f32,
    origin_y: f32,
) -> Element<'static, Message> {
    Column::with_children(vec![
        Space::new().height(offset.y - origin_y).into(),
        row![Space::new().width(offset.x - origin_x), tile].into(),
    ])
    .into()
}

fn tab_drag_preview_panel(browser: &FileBrowser) -> Option<Element<'_, Message>> {
    let location = browser.tab_drag_preview()?;
    Some(
        container(tab_title_content(location))
            .padding([7, 10])
            .width(Length::Fixed(TAB_DRAG_PREVIEW_WIDTH))
            .style(context_menu_style)
            .into(),
    )
}

fn pane_drag_preview_panel(browser: &FileBrowser) -> Option<Element<'_, Message>> {
    let location = browser.pane_drag_preview()?;
    Some(
        container(tab_title_content(location))
            .padding([7, 10])
            .width(Length::Fixed(TAB_DRAG_PREVIEW_WIDTH))
            .style(context_menu_style)
            .into(),
    )
}

/// 标签标题。图标一律用正文色：标签条和拖动中的标签都不再垫强调色底。
fn tab_title_content<'a>(location: &BrowserLocation) -> Row<'a, Message> {
    match location {
        BrowserLocation::Directory(directory) => directory_title_content(directory),
        BrowserLocation::Trash => title_row(IconSymbol::Trash, tr!("Trash")),
        BrowserLocation::Search(search) => title_row(IconSymbol::Search, search_tab_title(search)),
        BrowserLocation::Network(place) => title_row(
            IconSymbol::Network,
            crate::app::network_neighborhood::neighborhood_label(place),
        ),
        BrowserLocation::Administrator(directory) => {
            title_row(IconSymbol::Lock, tab_title_text(directory))
        }
    }
}

fn search_tab_title(search: &crate::model::SearchWorkspaceState) -> String {
    let terms = search.input.trim();
    if terms.is_empty() {
        tr!("Search")
    } else {
        tr!("Search “%1”", terms)
    }
}

fn directory_title_content<'a>(directory: &Path) -> Row<'a, Message> {
    title_row(IconSymbol::Folder, tab_title_text(directory))
}

/// 标题太长时中间省略到 `TAB_LABEL_MAX_CHARS` 个字，鼠标停一会儿显示全文。
fn title_row<'a>(symbol: IconSymbol, title: String) -> Row<'a, Message> {
    let shown = format_middle_ellipsized_text(&title, TAB_LABEL_MAX_CHARS);
    let label: Element<'a, Message> = if shown == title {
        readable_text(shown).into()
    } else {
        tooltip(
            readable_text(shown),
            full_name_bubble(title),
            iced::widget::tooltip::Position::Bottom,
        )
        .into()
    };
    row![themed_icon(symbol, IconTone::Normal, TAB_ICON_SIZE), label]
        .spacing(6)
        .align_y(Alignment::Center)
}

fn tab_title_text(directory: &Path) -> String {
    directory
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| directory.to_string_lossy().into_owned())
}

/// 图标颜色向背景色褪色(fade 0=原色,1=完全融入背景):拖拽堆叠的
/// 后层用它做出深浅层次。
pub(super) fn faded_themed_icon(
    symbol: IconSymbol,
    tone: IconTone,
    size: f32,
    fade: f32,
) -> Svg<'static, Theme> {
    symbol.view(size).style(move |theme, status| {
        let mut style = icon_tone_style(tone)(theme, status);
        if let Some(color) = style.color.as_mut() {
            let background = bennu_theme::ui_colors(theme).background;
            *color = mix_color(*color, background, fade);
        }
        style
    })
}

fn mix_color(from: iced::Color, to: iced::Color, t: f32) -> iced::Color {
    iced::Color {
        r: from.r + (to.r - from.r) * t,
        g: from.g + (to.g - from.g) * t,
        b: from.b + (to.b - from.b) * t,
        a: from.a,
    }
}
