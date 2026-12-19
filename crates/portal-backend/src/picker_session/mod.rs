//! 每个选择窗口的核心状态机：目录导航（含历史栈）、条目选择、目录原地
//! 展开（访达列表语义）、SaveFile 命名与覆盖确认、地址栏编辑。不触碰
//! iced 类型，效果以 `SessionEffect` 输出由上层翻译执行，保证逻辑可
//! 脱离窗口环境单测。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use bennu_localization::tr;
use bennu_theme::address_bar::{AddressBarTransition, AddressEditingSession};
use tokio::sync::oneshot;

use file_core::entry::{DirectoryEntry, FileKind};

use crate::dbus_file_chooser::PickerResolution;
use crate::filter::PickerFilter;
use crate::picker_request::{FilterRule, PickerChoice, PickerKind, PickerRequestSpec};

mod address_editing;
mod choices;
mod columns;
mod confirm;
pub(crate) mod context_menu;
pub(crate) mod conversion;
mod drop_in;
mod effects;
pub(crate) mod entry_attributes;
mod expansion;
mod keyboard_nav;
mod list_sort;
pub(crate) mod marquee;
mod messages;
mod navigation;
pub(crate) mod new_folder;
pub(crate) mod paste;
pub(crate) mod phone_receive;
mod picker_location;
mod refresh;
pub(crate) mod scan;
pub(crate) mod scrollbar;
mod search;
mod selection;
mod shown;
mod sidebar;
pub(crate) mod sidebar_searches;
pub(crate) mod thumbnails;
mod view_mode;
mod visible_windows;

/// 多栏栏几何常量再导出：view 层与 columns 子模块同源。
pub(crate) use columns::{COLUMNS_SCALE, MIN_LANE_WIDTH, VISIBLE_LANE_COUNT};

/// 行几何唯一真值再导出：view 层行高/间距与各子模块同源（模块本身
/// 保持私有，只放行这两个常量）。
pub(crate) use scan::{scan_location, DirectoryListing, DirectoryScanResult};
use scrollbar::ScrollbarViewport;
pub(crate) use scrollbar::SessionScrollRegion;
pub(crate) use sidebar::{
    load_bennu_folders, load_devices, load_folder_styles, load_network_states, load_sidebar_places,
    load_tags, PickerSidebarState, SidebarEntryId, SidebarPart,
};

pub(crate) use address_editing::PathSuggestionDirection;
use columns::ColumnsState;
pub(crate) use effects::SessionEffect;
use expansion::ExpansionState;
use keyboard_nav::KeyboardNavState;
pub(crate) use messages::SessionMessage;
pub(crate) use picker_location::{PickerLocation, SearchSpec};
pub(crate) use view_mode::{PickerViewMode, ICON_GRID_EDGE};

pub(crate) use expansion::PickerRow;
pub(crate) use list_sort::{ListColumn, ListSort};
use selection::EntrySelection;
pub(crate) use selection::SelectionGesture;

/// 上次关窗时记下的选择：视图、排序、隐藏文件、侧栏宽度、照片带不带拍摄地点、大图片缩不缩小。
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct DisplayChoices {
    pub(crate) view_mode: PickerViewMode,
    pub(crate) list_sort: ListSort,
    pub(crate) show_hidden: bool,
    /// 侧栏宽度；没记过用默认的。
    pub(crate) sidebar_width: Option<f32>,
    pub(crate) photo_location: conversion::PhotoLocation,
    pub(crate) image_size: conversion::ImageSize,
}

#[cfg(test)]
impl DisplayChoices {
    pub(crate) fn viewing(view_mode: PickerViewMode) -> Self {
        Self {
            view_mode,
            ..Self::default()
        }
    }
}

pub(crate) struct PickerSession {
    request_path: String,
    kind: PickerKind,
    accept_label: Option<String>,
    /// 调用方指定的窗口标题；仅作显示，空缺时回落模式默认标题。
    title: Option<String>,
    filters: Vec<FilterRule>,
    active_filter: PickerFilter,
    location: PickerLocation,
    listing: DirectoryListing,
    /// 已展开目录：路径 → 子内容。导航切换目录时整体清空。
    expansions: HashMap<PathBuf, ExpansionState>,
    /// 扁平化可见行（根 + 展开子级），`refresh_rows` 是唯一重建点。
    rows: Vec<PickerRow>,
    /// 选中集与锚点，按路径记（见 selection 子模块）。
    selection: EntrySelection,
    /// 指针下的条目。
    hovered: Option<PathBuf>,
    /// 进行中的鼠标框选，见 marquee 子模块。
    marquee: Option<marquee::Marquee>,
    /// 开着的右键菜单、正在改名的条目，见 context_menu 子模块。
    context_menu: Option<context_menu::ContextMenu>,
    rename_draft: Option<context_menu::RenameDraft>,
    /// 键盘光标（路径）与 type-ahead 缓冲，见子模块。
    keyboard_nav: KeyboardNavState,
    name_input: String,
    /// 调用方 choices 选项（选中值由 ChoiceSelected 簿记，回信时按
    /// 顺序回传）；三种模式都可携带。
    choices: Vec<PickerChoice>,
    /// SaveFile/SaveFiles 二次确认目标集：非空时确认按钮变为"覆盖"。
    /// SaveFile 场景即长度 1；SaveFiles 只装冲突子集（确认后仍返回
    /// 全部目标）。
    overwrite_targets: Vec<PathBuf>,
    /// 地址栏编辑会话（共享层模型）；None = 面包屑态。
    address_editing: Option<AddressEditingSession>,
    /// 面包屑 ↔ 编辑渐变过渡；退出方向携带草稿快照供渐出帧渲染。
    address_bar_transition: Option<AddressBarTransition>,
    /// 面包屑 Home 段折叠基准：共享 breadcrumb_segments 用它把家目录
    /// 收成 House 图标。
    home_dir: PathBuf,
    /// 编辑会话 id 发号器：防陈旧凭据的会话身份部分，跨进入/退出
    /// 单调递增，旧会话的迟到回信永远对不上新会话。
    next_address_editing_session_id: u64,
    /// 位置访问历史（含回收站）；`history_position` 指向当前位置（侧键后退/前进）。
    history: Vec<PickerLocation>,
    history_position: usize,
    /// 业务视口缓存：逻辑见子模块 scrollbar。
    scroll_viewports: HashMap<SessionScrollRegion, ScrollbarViewport>,
    /// 侧边栏子状态（数据/宽度/拖宽/提示），见 sidebar 子模块。
    sidebar: PickerSidebarState,
    /// 行内缩略图调度状态（就绪 LRU/在途/排队/失败 backoff），见子模块。
    thumbnails: thumbnails::SessionThumbnailState,
    /// 看得见的条目要读的扩展属性（标签、文件夹样式），见子模块。
    attribute_reads: entry_attributes::EntryAttributeReads,
    shown: shown::ShownRanges,
    /// 用户选的视图（列表/大图/多栏），跨窗口记忆的也是它；实际显示方式见
    /// `view_mode()`。
    chosen_view_mode: PickerViewMode,
    /// 排序（列表列头改，三种视图共用），跨窗口记忆。
    list_sort: ListSort,
    /// 显示以 `.` 开头的条目（Ctrl+H），跨窗口记忆。
    show_hidden: bool,
    /// 选中格式不符时的自动转换（编码器、进度、失败原因），见 conversion 子模块。
    conversion: conversion::ConversionState,
    /// 搜索框、内容开关和结果的排序、命中段落，见 search 子模块。
    search: search::SearchBox,
    /// 正在起名的新文件夹（顶栏按钮弹出的小框），见 new_folder 子模块。
    new_folder: Option<new_folder::NewFolderDraft>,
    /// 多栏视图状态（栏链/焦点栏/逐栏光标选中），语义见 columns 子模块。
    columns: ColumnsState,
    /// 视图切换后待揭示的主选中项：切换瞬间视口缓存仍是旧视图几何，
    /// 推迟到 List 探针回信（新几何就位）再滚动；按路径记，行集已变则丢弃。
    pending_view_switch_reveal: Option<PathBuf>,
    /// 进了一个文件夹、等列表载好要落到的条目（别处双击的文件、拖进来的文件），见 navigation 子模块。
    pending_landing: Option<navigation::PendingLanding>,
    /// 从手机接收到了哪一步；没在收是 None。
    phone_receive: Option<phone_receive::PhoneReceive>,
    reply: Option<oneshot::Sender<PickerResolution>>,
}

impl PickerSession {
    pub(crate) fn new(
        invocation_spec: &PickerRequestSpec,
        request_path: String,
        start_directory: PathBuf,
        display: DisplayChoices,
        reply: oneshot::Sender<PickerResolution>,
    ) -> Self {
        let PickerRequestSpec {
            kind,
            accept_label,
            title,
            filters,
            active_filter,
            choices,
            ..
        } = invocation_spec;
        let active_filter = active_filter
            .and_then(|index| filters.get(index))
            .map(|rule| PickerFilter::from_rules(vec![rule.clone()]))
            .unwrap_or_else(|| {
                if filters.is_empty() {
                    PickerFilter::unconstrained()
                } else {
                    PickerFilter::from_rules(filters[..1].to_vec())
                }
            });
        let name_input = match kind {
            PickerKind::SaveFile { default_name } => default_name.clone().unwrap_or_default(),
            _ => String::new(),
        };
        PickerSession {
            request_path,
            kind: kind.clone(),
            accept_label: accept_label.clone(),
            title: title.clone(),
            filters: filters.clone(),
            active_filter,
            location: PickerLocation::Directory(start_directory.clone()),
            listing: DirectoryListing::Pending,
            expansions: HashMap::new(),
            rows: Vec::new(),
            selection: EntrySelection::default(),
            hovered: None,
            marquee: None,
            context_menu: None,
            rename_draft: None,
            keyboard_nav: KeyboardNavState::default(),
            name_input,
            choices: choices.clone(),
            overwrite_targets: Vec::new(),
            address_editing: None,
            address_bar_transition: None,
            home_dir: file_core::app_dirs::home_dir(),
            next_address_editing_session_id: 0,
            history: vec![PickerLocation::Directory(start_directory.clone())],
            history_position: 0,
            scroll_viewports: HashMap::new(),
            sidebar: PickerSidebarState::with_width(display.sidebar_width),
            thumbnails: thumbnails::SessionThumbnailState::new(::thumbnails::thumbnail_cache_dir()),
            attribute_reads: entry_attributes::EntryAttributeReads::default(),
            shown: shown::ShownRanges::default(),
            chosen_view_mode: display.view_mode,
            list_sort: display.list_sort,
            show_hidden: display.show_hidden,
            columns: ColumnsState::new(start_directory),
            conversion: conversion::ConversionState::new(
                display.photo_location,
                display.image_size,
            ),
            new_folder: None,
            search: search::SearchBox::default(),
            pending_view_switch_reveal: None,
            pending_landing: None,
            phone_receive: None,
            reply: Some(reply),
        }
    }

    pub(crate) fn request_path(&self) -> &str {
        &self.request_path
    }

    pub(crate) fn location(&self) -> &PickerLocation {
        &self.location
    }

    /// 正在看的真实目录；回收站没有。
    pub(crate) fn current_directory(&self) -> Option<&Path> {
        self.location.directory()
    }

    pub(crate) fn listing(&self) -> &DirectoryListing {
        &self.listing
    }

    pub(crate) fn rows(&self) -> &[PickerRow] {
        &self.rows
    }

    /// 选中的行号（测试断言用；运行时一律按路径）。
    #[cfg(test)]
    pub(crate) fn selection(&self) -> Vec<usize> {
        self.rows
            .iter()
            .enumerate()
            .filter(|(_, row)| self.selection.contains(row.entry.path()))
            .map(|(index, _)| index)
            .collect()
    }

    pub(crate) fn filters(&self) -> &[FilterRule] {
        &self.filters
    }

    pub(crate) fn home_dir(&self) -> &Path {
        &self.home_dir
    }

    pub(crate) fn active_filter_label(&self) -> String {
        self.active_filter.label()
    }

    pub(crate) fn kind(&self) -> &PickerKind {
        &self.kind
    }

    pub(crate) fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    pub(crate) fn name_input(&self) -> &str {
        &self.name_input
    }

    pub(crate) fn overwrite_targets(&self) -> &[PathBuf] {
        &self.overwrite_targets
    }

    /// 确认按钮文案：调用方 accept_label 优先，缺省按模式定。
    pub(crate) fn accept_button_label(&self) -> String {
        if let Some(label) = &self.accept_label {
            return label.clone();
        }
        match &self.kind {
            PickerKind::OpenFile {
                directory: true, ..
            } => tr!("Select"),
            PickerKind::OpenFile { .. } => tr!("Open"),
            PickerKind::SaveFile { .. } | PickerKind::SaveFiles { .. } => {
                if self.overwrite_targets.is_empty() {
                    tr!("Save")
                } else {
                    tr!("Overwrite")
                }
            }
        }
    }

    /// 确认按钮是否可点：保存要有目标目录，回收站不是目录，不能保存进去。
    pub(crate) fn can_confirm(&self) -> bool {
        if self.conversion_running() {
            return false;
        }
        match &self.kind {
            // 选文件夹时什么都没选 = 选当前所在的文件夹（GTK、KDE 同）；回收站不是文件夹。
            PickerKind::OpenFile {
                directory: true, ..
            } => !self.selection.is_empty() || self.target_directory().is_some(),
            PickerKind::OpenFile { .. } => !self.selection.is_empty(),
            PickerKind::SaveFile { .. } => {
                self.target_directory().is_some() && !self.name_input.trim().is_empty()
            }
            // 名字列表是调用方资产：非空即可确认，与 SaveFile 同样要有目标目录。
            PickerKind::SaveFiles { default_names } => {
                self.target_directory().is_some() && !default_names.is_empty()
            }
        }
    }

    /// 初始进入扫描（含侧边栏数据加载）。
    pub(crate) fn begin(&mut self) -> Vec<SessionEffect> {
        vec![
            SessionEffect::LoadSidebarData,
            SessionEffect::NavigateLocation(self.location.clone()),
        ]
    }

    pub(crate) fn update(&mut self, message: SessionMessage) -> SessionEffect {
        match message {
            SessionMessage::ScanReady(result) => {
                // 等着落的条目在根列表里：展开的文件夹先读好不算。
                let root_listing = result.location == self.location;
                self.apply_scan(*result);
                let landing = if root_listing {
                    self.land_pending()
                } else {
                    None
                };
                match landing {
                    Some(SessionEffect::None) | None => {
                        // 扫描回填改变列表/面包屑内容高度：核实滚动条溢出。
                        SessionEffect::VerifyScrollbarLayout
                    }
                    Some(effect) => effect,
                }
            }
            SessionMessage::PreviewEntryOpened { path, kind } => {
                self.open_in_containing_folder(path, kind)
            }
            SessionMessage::EntryClicked { path, gesture } => {
                self.land_on_entry(&path, gesture);
                SessionEffect::None
            }
            SessionMessage::EntryDoubleClicked { path } => self.activate_entry(&path),
            SessionMessage::EntriesChosen { paths, cursor } => {
                self.choose_entries(paths, cursor);
                SessionEffect::None
            }
            SessionMessage::MarqueePressed {
                region,
                at,
                gesture,
            } => {
                self.marquee_pressed(region, at, gesture);
                SessionEffect::None
            }
            SessionMessage::MarqueeDragged { region, at } => {
                self.marquee_dragged(region, at);
                SessionEffect::None
            }
            SessionMessage::EntryRightClicked { path, at } => {
                self.entry_right_clicked(path, at);
                SessionEffect::None
            }
            SessionMessage::BlankRightClicked { at } => {
                self.blank_right_clicked(at);
                SessionEffect::None
            }
            SessionMessage::ContextMenuDismissed => {
                self.context_menu_dismissed();
                SessionEffect::None
            }
            SessionMessage::ContextActionChosen(action) => self.context_action_chosen(action),
            SessionMessage::SelectionActionChosen(action) => self.selection_action_chosen(action),
            SessionMessage::RenameNameChanged(name) => {
                self.rename_name_changed(name);
                SessionEffect::None
            }
            SessionMessage::RenameSubmitted => self.rename_submitted(),
            SessionMessage::RenameCancelled => {
                self.rename_cancelled();
                SessionEffect::None
            }
            SessionMessage::EntryRenamed { result } => self.entry_renamed(result),
            SessionMessage::EntriesTrashed { failure } => self.entries_trashed(failure),
            SessionMessage::MarqueeReleased => {
                self.marquee_released();
                SessionEffect::None
            }
            SessionMessage::EntryExpandToggled { path } => self.toggle_expansion(&path),
            SessionMessage::NavigateUp => self.navigate_up(),
            SessionMessage::NavigateBack => self.navigate_back(),
            SessionMessage::NavigateForward => self.navigate_forward(),
            SessionMessage::NavigateHome => self.navigate_home(),
            SessionMessage::DirectoryChanged { directory } => self.directory_changed(directory),
            SessionMessage::ItemsDropped { items } => self.items_dropped(items),
            SessionMessage::PasteRequested => SessionEffect::ReadClipboard,
            SessionMessage::ClipboardRead(offer) => self.clipboard_read(offer),
            SessionMessage::PastedImageSaved(saved) => self.pasted_image_saved(saved),
            SessionMessage::PhoneReceive(message) => self.phone_receive_message(message),
            SessionMessage::RefreshPressed => self.refresh_pressed(),
            SessionMessage::BreadcrumbActivated { target } => {
                self.activate_breadcrumb_target(target)
            }
            SessionMessage::FilterSelected { rule } => {
                if let Some(rule) = self.filters.get(rule) {
                    self.active_filter = PickerFilter::from_rules(vec![rule.clone()]);
                    self.refresh_rows();
                }
                // 过滤切换重建行集：滚动内容高度骤变，需核实滚动条溢出。
                SessionEffect::VerifyScrollbarLayout
            }
            SessionMessage::NameInputChanged(text) => {
                self.name_input = text;
                // 改名后覆盖确认失效，需对新名字重新判定。
                self.overwrite_targets.clear();
                SessionEffect::None
            }
            SessionMessage::ConfirmPressed => self.confirm(),
            SessionMessage::DismissPressed => self.dismiss_pressed(),
            SessionMessage::ConversionProgressed { finished } => {
                self.conversion_progressed(finished);
                SessionEffect::None
            }
            SessionMessage::ConversionFinished { outcome } => self.conversion_finished(outcome),
            SessionMessage::PhotoLocationChosen(choice) => {
                self.photo_location_chosen(choice);
                SessionEffect::None
            }
            SessionMessage::ImageSizeChosen(choice) => {
                self.image_size_chosen(choice);
                SessionEffect::None
            }
            SessionMessage::ConversionEncodersReady(encoders) => {
                self.set_conversion_encoders(encoders);
                SessionEffect::VerifyScrollbarLayout
            }
            SessionMessage::OverwriteDeclined => {
                self.overwrite_targets.clear();
                SessionEffect::None
            }
            SessionMessage::FilterSelectionIgnored => SessionEffect::None,
            SessionMessage::EntryHovered { path } => {
                self.set_hovered(path);
                SessionEffect::None
            }
            SessionMessage::EntryHoverLeft { path } => {
                self.clear_hovered(&path);
                SessionEffect::None
            }
            SessionMessage::SelectAllPressed => {
                self.select_all();
                SessionEffect::None
            }
            SessionMessage::ListCursorMoved { delta, gesture } => {
                self.move_list_cursor(delta, gesture)
            }
            SessionMessage::ListCursorJumped { to_end, gesture } => {
                self.jump_list_cursor(to_end, gesture)
            }
            SessionMessage::ListPageMoved { pages, gesture } => self.move_list_page(pages, gesture),
            SessionMessage::ViewModeSelected { mode } => self.select_view_mode(mode),
            SessionMessage::SortColumnClicked { column } => self.sort_column_clicked(column),
            SessionMessage::SearchInputChanged(text) => self.search_input_changed(text),
            SessionMessage::SearchInputStabilized { generation } => {
                self.search_input_stabilized(generation)
            }
            SessionMessage::SearchSubmitted => self.search_submitted(),
            SessionMessage::SearchCleared => self.search_cleared(),
            SessionMessage::SearchFocusRequested => SessionEffect::FocusSearchInput,
            SessionMessage::NewFolderStarted => self.new_folder_started(),
            SessionMessage::NewFolderNameChanged(name) => {
                self.new_folder_name_changed(name);
                SessionEffect::None
            }
            SessionMessage::NewFolderSubmitted => self.new_folder_submitted(),
            SessionMessage::NewFolderCancelled => {
                self.new_folder_cancelled();
                SessionEffect::None
            }
            SessionMessage::NewFolderCreated { result } => self.new_folder_created(result),
            SessionMessage::HiddenFilesToggled => self.hidden_files_toggled(),
            SessionMessage::ColumnEntryClicked {
                lane,
                path,
                gesture,
            } => self.columns_entry_clicked(lane, &path, gesture),
            SessionMessage::ColumnEntriesChosen {
                lane,
                paths,
                cursor,
            } => self.columns_entries_chosen(lane, paths, cursor),
            SessionMessage::ColumnEntryDoubleClicked { lane, path } => {
                self.columns_entry_double_clicked(lane, &path)
            }
            SessionMessage::ColumnsBackwardRequested => self.columns_backward(),
            SessionMessage::ColumnsForwardRequested => self.columns_forward(),
            SessionMessage::TypeAheadChar { ch } => self.push_type_ahead_char(ch),
            SessionMessage::TypeAheadReset => {
                self.reset_type_ahead();
                SessionEffect::None
            }
            SessionMessage::AddressEditingStarted => self.begin_address_editing(),
            SessionMessage::AddressEditingStartedWith { text } => {
                self.begin_address_editing();
                self.update_address_draft(text)
            }
            SessionMessage::AddressEditChanged(text) => self.update_address_draft(text),
            SessionMessage::AddressSuggestionInputStabilized { request } => {
                self.load_stable_address_suggestions(&request)
            }
            SessionMessage::AddressSuggestionsLoaded {
                request,
                suggestions,
            } => self.accept_address_suggestions(&request, suggestions),
            SessionMessage::AddressSuggestionSelected { path } => {
                self.submit_address_suggestion(path)
            }
            SessionMessage::AddressEditingSubmitted => self.submit_address_editing(),
            SessionMessage::AddressEditingCancelled => self.cancel_address_editing(),
            SessionMessage::MoveSuggestionSelection { direction } => {
                self.move_path_suggestion_selection(direction)
            }
            SessionMessage::CompleteSuggestion { direction } => {
                self.complete_path_suggestion(direction)
            }
            SessionMessage::ChoiceSelected { id, value } => {
                self.choice_selected(&id, value);
                SessionEffect::None
            }
            SessionMessage::EntryAttributesRead { paths } => {
                self.attribute_reads.finished(&paths);
                // 读到了封面：文件夹要排封面图的缩略图。
                self.schedule_visible_thumbnails();
                SessionEffect::None
            }
            SessionMessage::ThumbnailReady { request, outcome } => {
                self.accept_thumbnail_ready(request, outcome);
                SessionEffect::None
            }
            SessionMessage::SidebarPartLoaded(part) => self.accept_sidebar_part(*part),
            SessionMessage::SidebarLocationPressed { path } => self.sidebar_location_pressed(path),
            SessionMessage::SidebarTrashPressed => self.sidebar_trash_pressed(),
            SessionMessage::SidebarSmartFolderPressed { query } => {
                self.sidebar_smart_folder_pressed(query)
            }
            SessionMessage::SidebarTagPressed { filter } => self.sidebar_tag_pressed(filter),
            SessionMessage::SidebarTagFoldToggled { key } => self.sidebar_tag_fold_toggled(key),
            SessionMessage::SidebarDevicePressed { id } => self.sidebar_device_pressed(id),
            SessionMessage::SidebarConnectionPressed { id } => self.sidebar_connection_pressed(id),
            SessionMessage::SidebarDeviceActionFinished { id, outcome } => {
                self.sidebar_device_action_finished(id, outcome)
            }
            SessionMessage::UnlockPassphraseChanged(passphrase) => {
                self.unlock_passphrase_changed(passphrase)
            }
            SessionMessage::UnlockRememberToggled(remember) => {
                self.unlock_remember_toggled(remember)
            }
            SessionMessage::UnlockSubmitted => self.unlock_submitted(),
            SessionMessage::UnlockCancelled => self.unlock_cancelled(),
            SessionMessage::UnlockFinished { id, outcome } => self.unlock_finished(id, outcome),
            SessionMessage::SidebarConnectionMountFinished { id, mount_path } => {
                self.sidebar_connection_mount_finished(id, mount_path)
            }
            SessionMessage::SidebarHoverLeft { entry } => {
                self.sidebar_hover_left(entry);
                SessionEffect::None
            }
            SessionMessage::EntriesShown { lane, shown } => {
                self.entries_shown(lane, shown);
                SessionEffect::None
            }
            SessionMessage::SidebarHoverChanged { entry } => {
                self.sidebar_hover_changed(entry);
                SessionEffect::None
            }
            SessionMessage::SidebarResizeStarted => {
                // main 层拦截处理（拖宽状态归指针事件层）。
                SessionEffect::None
            }
            // 滚动类消息由 scrollbar 子模块处理并产出 Task，main 层在进入
            // update 前已拦截路由；此臂仅为匹配穷尽兜底。
            SessionMessage::ScrollbarLayoutVerified { .. }
            | SessionMessage::ScrollbarViewportChanged { .. }
            | SessionMessage::ScrollReported { .. } => SessionEffect::None,
        }
    }

    /// 窗口被外部关闭（用户点 X 或 Request.Close）：未回复则视为取消。
    pub(crate) fn window_closed(mut self) {
        if let Some(reply) = self.reply.take() {
            let _ = reply.send(PickerResolution::Cancelled);
        }
    }

    pub(crate) fn apply_scan(&mut self, result: DirectoryScanResult) {
        let DirectoryScanResult { location, outcome } = result;
        if location == self.location {
            // 选中不在这里清：换目录时 enter_location 已经清过；同一目录重扫（建了文件夹、刷新）
            // 要留住还在的选中，refresh_rows 会去掉没了的。
            self.listing = match outcome {
                Ok(scan) => {
                    self.replace_search_matches(scan.search_matches);
                    DirectoryListing::Ready(self.sorted(scan.entries))
                }
                Err(details) => {
                    self.replace_search_matches(HashMap::new());
                    DirectoryListing::Failed(details)
                }
            };
            self.refresh_rows();
            return;
        }
        // 展开节点扫描：结果按路径回填；失败的展开自动收起。
        let PickerLocation::Directory(directory) = location else {
            return;
        };
        if let Some(state) = self.expansions.get_mut(&directory) {
            let sort = self.list_sort;
            match outcome {
                Ok(mut scan) => {
                    sort.sort(&mut scan.entries);
                    state.listing = DirectoryListing::Ready(scan.entries);
                }
                Err(_) => {
                    self.expansions.remove(&directory);
                }
            }
            self.refresh_rows();
            self.columns_listing_arrived(&directory);
        }
        // 既非根也非展开目标（已收起/已导航）：丢弃迟到结果。
    }

    /// 扁平化行列表的唯一重建点：根条目与展开子级在此统一过过滤规则，
    /// 选中/悬停索引在行数变化后重新验证。
    fn refresh_rows(&mut self) {
        // 光标所在的条目没了（删了、被过滤掉）时光标留在原来的位置上（Dolphin 同），先记下位置。
        let cursor_row = self
            .keyboard_nav
            .cursor()
            .and_then(|cursor| self.rows.iter().position(|row| row.entry.path() == cursor));
        self.rows.clear();
        if let DirectoryListing::Ready(entries) = &self.listing {
            let allowed: Vec<DirectoryEntry> = entries
                .iter()
                .filter(|entry| self.is_allowed(entry))
                .cloned()
                .collect();
            self.append_rows(&allowed, 0);
        }
        // 被收起、过滤掉、换了栏的条目不再算选中，确认不会返回看不见的东西。
        self.retain_scope_state();
        if self.view_mode() != PickerViewMode::Columns && self.keyboard_nav.cursor().is_none() {
            let last_row = self.rows.len().checked_sub(1);
            let landing = cursor_row
                .zip(last_row)
                .map(|(row, last_row)| self.rows[row.min(last_row)].entry.path().to_path_buf());
            if let Some(landing) = landing {
                self.keyboard_nav.place_cursor(&landing);
            }
        }
        self.sync_row_animation();
        // 行集重建即重算可见区间：扫描回填/展开/过滤都在此触发缩略图
        // 请求的积攒，main 层随后 drain 发起。
        self.schedule_visible_thumbnails();
    }

    /// 显不显示：隐藏文件看开关（Ctrl+H），其余看调用方的过滤规则——规则不收、但能转换成它要的格式的
    /// 也显示（确认时先转换，见 conversion 子模块）。
    fn is_allowed(&self, entry: &DirectoryEntry) -> bool {
        (self.show_hidden || !entry.is_hidden())
            && (self
                .active_filter
                .entry_allowed(&entry.name().to_string_lossy(), entry.followed_kind())
                || self.conversion_target_of_rejected(entry).is_some())
    }

    fn sorted(&self, mut entries: Vec<DirectoryEntry>) -> Vec<DirectoryEntry> {
        self.sort_root_entries(&mut entries);
        entries
    }

    fn append_rows(&mut self, entries: &[DirectoryEntry], depth: usize) {
        for entry in entries {
            let has_expansion = self.expansions.contains_key(entry.path());
            self.rows.push(PickerRow {
                entry: entry.clone(),
                depth,
                height_progress: 1.0,
                expand_progress: 0.0,
            });
            if !has_expansion {
                continue;
            }
            let children =
                self.expansions
                    .get(entry.path())
                    .and_then(|state| match &state.listing {
                        DirectoryListing::Ready(children) => Some(
                            children
                                .iter()
                                .filter(|child| self.is_allowed(child))
                                .cloned()
                                .collect::<Vec<_>>(),
                        ),
                        DirectoryListing::Pending | DirectoryListing::Failed(_) => None,
                    });
            if let Some(children) = children {
                self.append_rows(&children, depth + 1);
            }
        }
    }

    /// 目录行的展开开关（访达列表语义）：加载中忽略重复点击；再次
    /// 点击进入收起动画（不立即移除）。展开请求通过
    /// `SessionEffect::ScanDirectory` 发出，结果由 `apply_scan` 按
    /// 路径回填。
    fn toggle_expansion(&mut self, path: &Path) -> SessionEffect {
        let is_directory = self.rows.iter().any(|row| {
            row.entry.path() == path && row.entry.followed_kind() == FileKind::Directory
        });
        if !is_directory {
            return SessionEffect::None;
        }
        let path = path.to_path_buf();
        if let Some(state) = self.expansions.get_mut(&path) {
            if state.is_collapsing {
                // 收起动画中再点 = 反悔：恢复向展开推进（与主应用
                // open_list_directory 同语义），进度保持当前值。
                state.is_collapsing = false;
                return SessionEffect::None;
            }
            if matches!(state.listing, DirectoryListing::Pending) {
                return SessionEffect::None;
            }
            state.is_collapsing = true;
            return SessionEffect::None;
        }
        self.expansions.insert(
            path.clone(),
            ExpansionState {
                listing: DirectoryListing::Pending,
                is_collapsing: false,
                animation_progress: 0.0,
            },
        );
        self.refresh_rows();
        SessionEffect::ScanDirectory(path)
    }

    /// 是否存在进行中的展开/收起动画（含等待扫描的展开节点：其进度
    /// 仍在推进，箭头需要帧时钟驱动）或地址栏渐变过渡。
    pub(crate) fn is_animating(&self) -> bool {
        self.expansions
            .values()
            .any(|state| state.is_collapsing || state.animation_progress < 1.0)
            || self
                .address_bar_transition
                .as_ref()
                .is_some_and(|transition| !transition.is_complete())
    }
}

#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;
