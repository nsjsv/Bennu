//! 上下两条工具栏：按钮按下、「»」打开，以及画栏要问的状态（按钮能不能点、亮不亮，顶部此刻
//! 排一行还是两行）。

use iced::{Point, Rectangle, Task};

use bennu_theme::icons::IconSymbol;
use bennu_theme::segmented_buttons::SEGMENT_WIDTH;

use super::toolbar_editing::ToolbarEditingMessage;
use super::toolbar_file_drop::DroppedFilesCommand;
use super::toolbar_icons::ToolbarGlyph;
use super::transfer::TransferMessage;
use super::FileBrowser;
use crate::model::{
    BrowserLocation, BrowserPaneLayout, BrowserViewMode, ContextMenuState, Message,
    ToolbarMenuState, ToolbarOverflowMenuState,
};
use crate::operation_history::HistoryDirection;
use crate::right_dock::DockPanel;
use crate::shortcuts::{KeyPress, ShortcutAction, ShortcutTarget};
use crate::terminal_panel::TerminalPanelMessage;
use crate::toolbar::{user_rows, RowItems, ToolbarBar, ToolbarItem};

/// 动作按钮的图标：动作没有自己的图标。
pub(crate) const ACTION_ICON: IconSymbol = IconSymbol::Play;
pub(crate) const TOOLBAR_ICON_SIZE: f32 = 16.0;
/// 拖着选中统计、键盘状态进栏时留的空位：它们的宽度随内容变，取个看得出的宽度。
const TEXT_ITEM_DRAG_WIDTH: f32 = 96.0;

#[derive(Debug, Clone)]
pub(crate) enum ToolbarMessage {
    /// 工具栏上的按钮、「»」菜单里的一行按下：和按它的快捷键一样。
    Pressed(ShortcutTarget),
    /// 「»」按下。`items` 是这条栏里这次收起的项（布局里的下标），`anchor` 是「»」的位置。
    OverflowOpened {
        bar: ToolbarBar,
        items: Vec<usize>,
        anchor: Rectangle,
    },
    /// 右键一条栏。
    ContextMenuRequested {
        position: Point,
    },
    /// 右键菜单「自定义工具栏…」、设置里的入口。
    CustomizeRequested,
    /// 设置里换上的图片读完了；读不了是 `None`。
    PictureRead {
        path: std::path::PathBuf,
        handle: Option<iced::widget::image::Handle>,
    },
    /// 「选择图片…」选的图读完了：读得了才给这一项换上。
    ChosenPictureRead {
        item: ToolbarItem,
        path: std::path::PathBuf,
        read: Result<iced::widget::image::Handle, String>,
    },
    /// 拖到按钮上的文件在后台查完了：查得到的路径和它是不是文件夹。
    DroppedFilesInspected {
        command: DroppedFilesCommand,
        items: Vec<(std::path::PathBuf, bool)>,
    },
    /// 拖到「打开」上的文件按默认程序分好组了。
    DroppedFilesPlanned(Result<desktop_linux::DefaultOpenings, String>),
    /// 会开很多窗口的那次确认框：全部打开、取消。
    ManyOpeningsConfirmed,
    ManyOpeningsCanceled,
    Editing(ToolbarEditingMessage),
}

/// 工具栏按钮这一刻的样子。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolbarButtonState {
    Ready,
    /// 开关类命令开着、当前的视图模式。
    Lit,
    /// 这一刻做不了（没选中、没有历史、到顶了……），按了也不会有事。
    Unavailable,
}

/// 栏上能按的一项（按钮、终端抽屉开关）此刻怎么画、按了发什么。顶部、底部、「»」菜单都画它。
pub(crate) struct ToolbarPress {
    pub(crate) icon: ToolbarGlyph,
    /// 悬停提示、「»」菜单里的名字。按钮上只画图标（用户 2026-12-07：名字太占地方）。
    pub(crate) name: String,
    pub(crate) key: Option<KeyPress>,
    pub(crate) state: ToolbarButtonState,
    pub(crate) message: Message,
}

/// 顶部此刻的各项（布局里的带下标；临时展开的输入框不在布局里，下标是 `None`）和画成的行。
pub(crate) struct TopToolbar {
    pub(crate) slots: Vec<(Option<usize>, ToolbarItem)>,
    pub(crate) rows: Vec<RowItems>,
}

impl FileBrowser {
    pub(super) fn handle_toolbar_message(&mut self, message: ToolbarMessage) -> Task<Message> {
        match message {
            ToolbarMessage::Pressed(target) => {
                self.context_menu = None;
                match target {
                    ShortcutTarget::Builtin(action) => self.invoke_shortcut(action),
                    ShortcutTarget::Action(id) => self.invoke_action_from_keyboard(&id),
                }
            }
            ToolbarMessage::OverflowOpened { bar, items, anchor } => {
                self.context_menu = Some(ContextMenuState::ToolbarOverflow(
                    ToolbarOverflowMenuState { bar, items, anchor },
                ));
                Task::none()
            }
            ToolbarMessage::ContextMenuRequested { position } => {
                if self.toolbar_editing.is_none() {
                    self.context_menu =
                        Some(ContextMenuState::Toolbar(ToolbarMenuState { position }));
                }
                Task::none()
            }
            ToolbarMessage::CustomizeRequested => self.begin_toolbar_editing(),
            ToolbarMessage::PictureRead { path, handle } => {
                self.accept_toolbar_picture(path, handle);
                Task::none()
            }
            ToolbarMessage::ChosenPictureRead { item, path, read } => {
                self.accept_chosen_toolbar_picture(item, path, read)
            }
            ToolbarMessage::DroppedFilesInspected { command, items } => {
                self.run_dropped_files_command(command, items)
            }
            ToolbarMessage::DroppedFilesPlanned(planned) => self.accept_planned_openings(planned),
            ToolbarMessage::ManyOpeningsConfirmed => self.confirm_many_openings(),
            ToolbarMessage::ManyOpeningsCanceled => {
                self.many_openings = None;
                Task::none()
            }
            ToolbarMessage::Editing(message) => self.handle_toolbar_editing_message(message),
        }
    }

    pub(crate) fn top_toolbar(&self) -> TopToolbar {
        let layout = &self.user_config.toolbars;
        let mut slots: Vec<(Option<usize>, ToolbarItem)> = layout
            .items(ToolbarBar::Top)
            .iter()
            .cloned()
            .enumerate()
            .map(|(index, item)| (Some(index), item))
            .collect();
        // 地址栏、搜索框不在任何一条栏里时，用到的那一刻接在顶部末尾。
        if !layout.contains(&ToolbarItem::AddressBar) && self.address_editing.is_some() {
            slots.push((None, ToolbarItem::AddressBar));
        }
        if !layout.contains(&ToolbarItem::SearchBox)
            && (self.active_search().is_some() || self.summoned_search_box)
        {
            slots.push((None, ToolbarItem::SearchBox));
        }
        let rows = self.toolbar_rows(ToolbarBar::Top);
        TopToolbar { slots, rows }
    }

    /// 底部条此刻画成的行。
    pub(crate) fn bottom_toolbar_rows(&self) -> Vec<RowItems> {
        self.toolbar_rows(ToolbarBar::Bottom)
    }

    /// 一条栏画成的行：用户排了几行就是几行，窄了也不折（缩地址栏、收「»」）。编辑时只有一行、
    /// 这一行又有东西的栏下面多一条空行，放进去就有了第二行。
    fn toolbar_rows(&self, bar: ToolbarBar) -> Vec<RowItems> {
        let layout = &self.user_config.toolbars;
        let mut rows = user_rows(layout.second_row(bar));
        if self.toolbar_editing.is_some()
            && layout.second_row(bar).is_none()
            && layout
                .items(bar)
                .iter()
                .any(|item| self.toolbar_item_present(item))
        {
            rows.push(RowItems::NewRow);
        }
        rows
    }

    /// 内容顶栏（工具栏）此刻的高度：窗格区起点、悬浮安全区、右侧停靠区都按它让出顶部。
    pub(crate) fn main_toolbar_height(&self) -> f32 {
        crate::view::main_toolbar_height(self.top_toolbar().rows.len())
    }

    /// 排版之前就知道的宽度：按钮、搜索框。其余按种类处理，填 0。
    fn toolbar_item_known_width(&self, item: &ToolbarItem) -> f32 {
        match item {
            ToolbarItem::Button(_)
            | ToolbarItem::TerminalDrawer
            | ToolbarItem::LocalSend
            | ToolbarItem::LocalSendDevice(_) => SEGMENT_WIDTH,
            ToolbarItem::SearchBox => crate::view::search_box_width(self),
            ToolbarItem::AddressBar
            | ToolbarItem::SelectionSummary
            | ToolbarItem::KeyboardStatus
            | ToolbarItem::Separator
            | ToolbarItem::FlexibleSpace => 0.0,
        }
    }

    /// 拖着一项进栏时给它留多宽的空位：按钮、输入框按它们的宽度，看不见的项按编辑时画的那一格。
    pub(crate) fn toolbar_item_drag_width(&self, item: &ToolbarItem) -> f32 {
        match item {
            ToolbarItem::Button(_)
            | ToolbarItem::TerminalDrawer
            | ToolbarItem::LocalSend
            | ToolbarItem::LocalSendDevice(_)
            | ToolbarItem::SearchBox => self.toolbar_item_known_width(item),
            ToolbarItem::AddressBar => crate::toolbar::ADDRESS_BAR_MIN_WIDTH,
            ToolbarItem::SelectionSummary | ToolbarItem::KeyboardStatus => TEXT_ITEM_DRAG_WIDTH,
            ToolbarItem::Separator => crate::toolbar::EDITING_SEPARATOR_WIDTH,
            ToolbarItem::FlexibleSpace => crate::toolbar::EDITING_FLEXIBLE_SPACE_MIN_WIDTH,
        }
    }

    /// 收藏设备的默认图标和名字。收藏刚删掉、拖着的那一项还在时用通用的样子。
    pub(crate) fn local_send_device_look(&self, fingerprint: &str) -> (IconSymbol, String) {
        self.user_config
            .transfer_favorite_devices
            .iter()
            .find(|favorite| favorite.fingerprint == fingerprint)
            .map_or_else(
                || (IconSymbol::Monitor, tr!("LocalSend")),
                |favorite| {
                    (
                        crate::view::device_icon(favorite.device_type.as_deref()),
                        favorite.alias.clone(),
                    )
                },
            )
    }

    /// 能按的项此刻的样子；别的项是 `None`。拖着文件停在上面时亮起：松手就对这些文件做它的
    /// 事——不管平时这会儿能不能按。
    pub(crate) fn toolbar_press(&self, item: &ToolbarItem) -> Option<ToolbarPress> {
        let mut press = self.toolbar_press_at_rest(item)?;
        if self.toolbar_item_is_drop_hovered(item) {
            press.state = ToolbarButtonState::Lit;
        }
        Some(press)
    }

    fn toolbar_press_at_rest(&self, item: &ToolbarItem) -> Option<ToolbarPress> {
        match item {
            ToolbarItem::Button(target) => Some(ToolbarPress {
                icon: self.toolbar_glyph(
                    item,
                    match target {
                        ShortcutTarget::Builtin(action) => action.icon(),
                        ShortcutTarget::Action(_) => ACTION_ICON,
                    },
                ),
                name: self.shortcut_target_label(target),
                key: self.keymap().keys(target.clone()).first().copied(),
                state: self.toolbar_button_state(target),
                message: Message::Toolbar(ToolbarMessage::Pressed(target.clone())),
            }),
            // 不带快捷键：Ctrl+` 是「切换终端」命令，开着时会彻底关掉，和这个开关不是一回事。
            ToolbarItem::TerminalDrawer => Some(ToolbarPress {
                icon: ToolbarGlyph::Symbol(IconSymbol::Terminal),
                name: tr!("Show or Hide Terminal"),
                key: None,
                state: if self.terminal_panel.is_expanded() {
                    ToolbarButtonState::Lit
                } else {
                    ToolbarButtonState::Ready
                },
                message: Message::TerminalPanel(TerminalPanelMessage::ToggleRequested),
            }),
            ToolbarItem::LocalSend => Some(ToolbarPress {
                icon: ToolbarGlyph::Symbol(IconSymbol::Send),
                name: tr!("LocalSend"),
                key: None,
                state: ToolbarButtonState::Ready,
                message: Message::Transfer(TransferMessage::LocalSendWindowRequested),
            }),
            // 点一下和侧栏一样只开窗口：点错了不会把文件发出去（用户 2026-12-07 定）。
            ToolbarItem::LocalSendDevice(fingerprint) => {
                let (icon, name) = self.local_send_device_look(fingerprint);
                Some(ToolbarPress {
                    icon: self.toolbar_glyph(item, icon),
                    name,
                    key: None,
                    state: ToolbarButtonState::Ready,
                    message: Message::Transfer(TransferMessage::LocalSendWindowRequested),
                })
            }
            ToolbarItem::AddressBar
            | ToolbarItem::SearchBox
            | ToolbarItem::SelectionSummary
            | ToolbarItem::KeyboardStatus
            | ToolbarItem::Separator
            | ToolbarItem::FlexibleSpace => None,
        }
    }

    /// 动作文件被删了、设备不在收藏里了的按钮不显示（布局里留着，回来就又出现）。
    pub(crate) fn toolbar_item_present(&self, item: &ToolbarItem) -> bool {
        match item {
            ToolbarItem::Button(ShortcutTarget::Action(id)) => self.action_library.contains(id),
            ToolbarItem::LocalSendDevice(fingerprint) => self
                .user_config
                .transfer_favorite_devices
                .iter()
                .any(|favorite| favorite.fingerprint == *fingerprint),
            _ => true,
        }
    }

    /// 每个判断都不随条目数、选中数变慢：工具栏每画一次都要问。动作不变灰：它按选中项的类型
    /// 匹配，点了不适用会提示。
    pub(crate) fn toolbar_button_state(&self, target: &ShortcutTarget) -> ToolbarButtonState {
        let ShortcutTarget::Builtin(action) = target else {
            return ToolbarButtonState::Ready;
        };
        if self.command_is_on(*action) {
            ToolbarButtonState::Lit
        } else if self.command_is_available(*action) {
            ToolbarButtonState::Ready
        } else {
            ToolbarButtonState::Unavailable
        }
    }

    fn command_is_on(&self, action: ShortcutAction) -> bool {
        use ShortcutAction as A;
        let dock = self.right_dock.layout();
        match action {
            A::ColumnsView => self.tab().chosen_view_mode() == BrowserViewMode::Columns,
            A::ListView => self.tab().chosen_view_mode() == BrowserViewMode::List,
            A::IconsView => self.tab().chosen_view_mode() == BrowserViewMode::Icons,
            A::ToggleRightDock => dock.is_visible(),
            A::TogglePreviewPanel => dock.shows(DockPanel::Preview),
            A::ToggleInfoPanel => dock.shows(DockPanel::Info),
            A::ToggleTaskLogPanel => dock.shows(DockPanel::TaskLog),
            A::ToggleFolderTreePanel => dock.shows(DockPanel::FolderTree),
            A::ToggleQuickActionsPanel => dock.shows(DockPanel::QuickActions),
            A::ToggleRightDockLock => dock.is_locked(),
            A::ToggleHiddenFiles => self.options.include_hidden,
            A::ToggleSplit => matches!(self.pane_layout, BrowserPaneLayout::Split { .. }),
            A::ToggleTerminal => self.terminal_panel.is_expanded(),
            A::ToggleSidebar => self.sidebar_visible(),
            _ => false,
        }
    }

    /// 和命令自己提前返回用的是同一个查询。
    fn command_is_available(&self, action: ShortcutAction) -> bool {
        use ShortcutAction as A;
        let in_trash = self.tab().location == BrowserLocation::Trash;
        match action {
            A::NavigateBack => !self.tab().back_stack.is_empty(),
            A::NavigateForward => !self.tab().forward_stack.is_empty(),
            A::NavigateUp => self.up_destination().is_some(),
            A::OpenSelected | A::RenameSelected | A::OpenInNewTab | A::OpenInNewWindow => {
                self.tab().selected.is_some()
            }
            A::Copy | A::Cut | A::DuplicateSelected | A::CreateSymlink => {
                !in_trash && self.has_active_file_selection()
            }
            A::Delete | A::DeletePermanently | A::CopyPath | A::FileProperties | A::EditTags => {
                self.has_active_file_selection()
            }
            A::NewFolderFromSelection => {
                self.has_active_file_selection() && self.keyboard_target_directory().is_some()
            }
            A::Paste => self.paste_target().is_some(),
            A::NewFolder | A::NewFile => !in_trash && self.keyboard_creation_directory().is_some(),
            A::Undo => self.operation_history.has_entries(HistoryDirection::Undo),
            A::Redo => self.operation_history.has_entries(HistoryDirection::Redo),
            A::RestoreClosedTab => !self.closed_tabs.is_empty(),
            A::NextTab | A::PreviousTab | A::MoveTabLeft | A::MoveTabRight => {
                self.open_tab_count() > 1
            }
            A::FocusOtherPane => self.other_pane_id().is_some(),
            A::CopyToOtherPane | A::MoveToOtherPane => {
                self.other_pane_landing().is_some() && self.has_active_file_selection()
            }
            A::TerminalCloseTab | A::TerminalFind => {
                self.terminal_panel.active_session_id.is_some()
            }
            _ => true,
        }
    }
}

#[cfg(test)]
#[path = "toolbar_tests.rs"]
mod tests;
