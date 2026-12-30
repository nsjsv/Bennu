//! 每个选择窗口的核心状态机：目录导航（含历史栈）、条目选择、目录原地
//! 展开、SaveFile 命名与覆盖确认、地址栏编辑。效果以 `SessionEffect` 输出由上层翻译执行，
//! 保证逻辑可脱离窗口环境单测。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use bennu_localization::tr;
use bennu_theme::address_bar::AddressEditingSession;
use tokio::sync::oneshot;
use tondo_ui::Selection;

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
mod entry_list;
mod expansion;
mod keyboard_nav;
mod list_sort;
mod messages;
mod navigation;
pub(crate) mod new_folder;
pub(crate) mod paste;
pub(crate) mod phone_receive;
mod picker_location;
mod refresh;
pub(crate) mod scan;
mod search;
mod selection;
mod shown;
mod sidebar;
pub(crate) mod sidebar_searches;
mod texts;
pub(crate) mod thumbnails;
mod view_mode;

/// 多栏栏几何常量再导出：view 层与 columns 子模块同源。
pub(crate) use columns::VISIBLE_LANE_COUNT;
pub(crate) use confirm::check_answer;
use confirm::SaveHoldReason;

/// 行几何唯一真值再导出：view 层行高/间距与各子模块同源（模块本身
/// 保持私有，只放行这两个常量）。
pub(crate) use scan::{scan_location, DirectoryListing, DirectoryScanResult};
pub(crate) use sidebar::{
    load_bennu_folders, load_devices, load_folder_styles, load_network_states, load_sidebar_places,
    load_tags, PickerSidebarState, SidebarPart,
};

pub(crate) use address_editing::PathSuggestionDirection;
use columns::ColumnsState;
pub(crate) use effects::SessionEffect;
use entry_list::EntryList;
use expansion::ExpansionState;
use keyboard_nav::KeyboardNavState;
pub(crate) use messages::SessionMessage;
pub(crate) use picker_location::{PickerLocation, SearchSpec};
pub(crate) use view_mode::{PickerViewMode, ICON_GRID_EDGE};

pub(crate) use entry_list::PickerRow;
pub(crate) use list_sort::{ListColumn, ListSort};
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
    /// 显示着的条目，列表、大图一串，多栏每栏一串（不会一串都没有）；`refresh_rows`、`refresh_list` 是唯一重建点。
    lists: Vec<EntryList>,
    /// 选中的、Shift 的起点、键盘光标（见 selection 子模块）。
    selection: Selection,
    /// 按右键弹出的菜单对着谁，见 context_menu 子模块。
    pointed_menu: Option<context_menu::PointedMenu>,
    /// 正在改名的条目，见 context_menu 子模块。
    rename_draft: Option<context_menu::RenameDraft>,
    /// type-ahead 缓冲，见子模块。
    keyboard_nav: KeyboardNavState,
    name_input: String,
    /// 调用方 choices 选项（选中值由 ChoiceSelected 簿记，回信时按
    /// 顺序回传）；三种模式都可携带。
    choices: Vec<PickerChoice>,
    /// SaveFile/SaveFiles 二次确认目标集：非空时确认按钮变为"覆盖"。
    /// SaveFile 场景即长度 1；SaveFiles 只装冲突子集（确认后仍返回
    /// 全部目标）。
    save_hold: Option<confirm::SaveHold>,
    /// 地址栏编辑会话（共享层模型）；None = 面包屑态。
    address_editing: Option<AddressEditingSession>,
    /// 面包屑 Home 段折叠基准：共享 breadcrumb_segments 用它把家目录
    /// 收成 House 图标。
    home_dir: PathBuf,
    /// 编辑会话 id 发号器：防陈旧凭据的会话身份部分，跨进入/退出
    /// 单调递增，旧会话的迟到回信永远对不上新会话。
    next_address_editing_session_id: u64,
    /// 位置访问历史（含回收站）；`history_position` 指向当前位置（侧键后退/前进）。
    history: Vec<PickerLocation>,
    history_position: usize,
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
            lists: vec![EntryList::default()],
            selection: Selection::default(),
            pointed_menu: None,
            rename_draft: None,
            keyboard_nav: KeyboardNavState::default(),
            name_input,
            choices: choices.clone(),
            save_hold: None,
            address_editing: None,
            home_dir: file_core::app_dirs::home_dir(),
            next_address_editing_session_id: 0,
            history: vec![PickerLocation::Directory(start_directory.clone())],
            history_position: 0,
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
        &self.lists[0].rows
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

    /// 等用户答应覆盖的。
    pub(crate) fn overwrite_targets(&self) -> &[PathBuf] {
        match self.save_hold.as_ref().map(|hold| &hold.reason) {
            Some(SaveHoldReason::Overwrites(taken)) => taken,
            Some(SaveHoldReason::Impossible(_)) | None => &[],
        }
    }

    /// 点了保存却存不进去，为什么。
    pub(crate) fn save_problem(&self) -> Option<&str> {
        match self.save_hold.as_ref().map(|hold| &hold.reason) {
            Some(SaveHoldReason::Impossible(problem)) => Some(problem),
            Some(SaveHoldReason::Overwrites(_)) | None => None,
        }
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
                if self.overwrite_targets().is_empty() {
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
            PickerKind::OpenFile {
                directory: true, ..
            } => !self.selection.is_empty() || self.folder_itself().is_some(),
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
        let effect = self.take_in(message);
        self.drop_outdated_save_hold();
        self.drop_outdated_conversion_failure();
        effect
    }

    fn take_in(&mut self, message: SessionMessage) -> SessionEffect {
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
                        SessionEffect::None
                    }
                    Some(effect) => effect,
                }
            }
            SessionMessage::OpenedByPath { path, kind } => {
                self.open_in_containing_folder(path, kind)
            }
            SessionMessage::EntryDoubleClicked { path } => self.activate_entry(&path),
            SessionMessage::EntriesChosen(chosen) => {
                self.choose(chosen);
                SessionEffect::None
            }
            SessionMessage::MenuTargeted { lane, targets } => {
                self.pointed_menu = Some(context_menu::PointedMenu { lane, targets });
                SessionEffect::None
            }
            SessionMessage::MenuActionChosen(action) => self.menu_action_chosen(action),
            SessionMessage::MenuClosed => {
                self.pointed_menu = None;
                SessionEffect::None
            }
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
                SessionEffect::None
            }
            SessionMessage::NameInputChanged(text) => {
                self.name_input = text;
                SessionEffect::None
            }
            SessionMessage::ConfirmPressed => self.confirm(),
            SessionMessage::AnswerChecked(checked) => self.accept_checked_answer(checked),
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
                SessionEffect::None
            }
            SessionMessage::OverwriteDeclined => {
                self.save_hold = None;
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
            SessionMessage::ColumnEntriesChosen { lane, chosen } => {
                self.columns_entries_chosen(lane, chosen);
                SessionEffect::None
            }
            SessionMessage::ColumnChoiceSettled { lane, how } => {
                self.columns_choice_settled(lane, how)
            }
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
            SessionMessage::SidebarSectionFoldToggled { section } => {
                self.sidebar.folded.toggle(section);
                SessionEffect::None
            }
            SessionMessage::SidebarBennuFoldersFoldToggled => {
                let folded = &mut self.sidebar.bennu_folders_folded;
                *folded = !*folded;
                SessionEffect::None
            }
            SessionMessage::SidebarTagFoldToggled { key } => self.sidebar_tag_fold_toggled(key),
            SessionMessage::SidebarAllTagsToggled => self.sidebar_all_tags_toggled(),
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
            SessionMessage::EntriesShown {
                lane,
                shown,
                motion,
            } => {
                self.thumbnails.visible_entries_changed(motion);
                self.entries_shown(lane, shown);
                SessionEffect::None
            }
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
        // 展开节点扫描：结果按路径回填；失败的展开自动收起，多栏的那一栏写上原因。
        let PickerLocation::Directory(directory) = location else {
            return;
        };
        let columns = self.view_mode() == PickerViewMode::Columns;
        if let Some(state) = self.expansions.get_mut(&directory) {
            let sort = self.list_sort;
            match outcome {
                Ok(mut scan) => {
                    sort.sort(&mut scan.entries);
                    state.listing = DirectoryListing::Ready(scan.entries);
                }
                Err(details) if columns => state.listing = DirectoryListing::Failed(details),
                Err(_) => {
                    self.expansions.remove(&directory);
                }
            }
            match self.view_mode() {
                // 别的栏没变，不跟着重建。
                PickerViewMode::Columns => {
                    let chain = self.columns.chain();
                    if let Some(lane) = chain.iter().position(|shown| *shown == directory) {
                        self.refresh_list(lane);
                    }
                }
                PickerViewMode::List | PickerViewMode::Icons => self.refresh_rows(),
            }
            self.columns_listing_arrived(&directory);
        }
        // 既非根也非展开目标（已收起/已导航）：丢弃迟到结果。
    }

    /// 显示着的全部重建一遍：读好了、展开、过滤、排序、换视图。
    fn refresh_rows(&mut self) {
        let count = match self.view_mode() {
            PickerViewMode::Columns => self.columns.chain().len(),
            PickerViewMode::List | PickerViewMode::Icons => 1,
        };
        self.lists.resize_with(count, EntryList::default);
        for list in 0..count {
            self.refresh_list(list);
        }
    }

    /// 第 `index` 串照现在读到的重建；选中、光标、菜单对着的跟着条目走，确认不会返回看不见的东西。
    fn refresh_list(&mut self, index: usize) {
        let mut rows = Vec::new();
        let columns = self.view_mode() == PickerViewMode::Columns;
        let source = match columns {
            true => self.column_source(index),
            false => &self.listing,
        };
        if let DirectoryListing::Ready(entries) = source {
            rows.reserve(entries.len());
            self.append_rows(&mut rows, entries, 0);
        }
        let mut fresh = EntryList {
            rows,
            ..EntryList::default()
        };
        fresh.unselectable = fresh.runs(|entry| !self.entry_selectable(entry));
        fresh.photos = fresh.runs(|entry| conversion::photo_kind(entry).is_some());
        fresh.converting = fresh.runs(|entry| self.conversion_target(entry).is_some());
        if columns {
            let opened = self.columns.chain().get(index + 1);
            fresh.opened = opened.and_then(|opened| fresh.position(opened));
        }
        let stale = std::mem::replace(&mut self.lists[index], fresh);
        let fresh = &self.lists[index];
        if let Some(menu) = &mut self.pointed_menu {
            if menu.lane.unwrap_or(0) == index {
                menu.targets = fresh.followed(&stale, &menu.targets);
            }
        }
        if index == self.scope_index() {
            let followed = fresh.followed(&stale, &self.selection);
            self.selection = followed.without(&fresh.unselectable);
        }
        // 行变了就重算看得见的那几项要的缩略图，main 层随后发起。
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

    /// `entries` 里显示的那些，展开着的把里面的接在后面（多栏里展开的是右边的栏，不接）。
    fn append_rows(&self, rows: &mut Vec<PickerRow>, entries: &[DirectoryEntry], depth: usize) {
        let folds = self.view_mode() != PickerViewMode::Columns;
        for entry in entries.iter().filter(|entry| self.is_allowed(entry)) {
            let expansion = match folds {
                true => self.expansions.get(entry.path()),
                false => None,
            };
            rows.push(PickerRow {
                entry: entry.clone(),
                depth,
                is_open: expansion.is_some(),
            });
            if let Some(DirectoryListing::Ready(children)) = expansion.map(|open| &open.listing) {
                self.append_rows(rows, children, depth + 1);
            }
        }
    }

    /// 目录行的展开开关：开着的收起，没开的展开；还在读时的重复点击不管。读文件夹通过
    /// `SessionEffect::ScanDirectory` 发出，由 `apply_scan` 按路径回填。
    fn toggle_expansion(&mut self, path: &Path) -> SessionEffect {
        let row = self.lists[0].position(path);
        if row.map(|row| self.lists[0].entry(row).followed_kind()) != Some(FileKind::Directory) {
            return SessionEffect::None;
        }
        let path = path.to_path_buf();
        if let Some(state) = self.expansions.get(&path) {
            if matches!(state.listing, DirectoryListing::Pending) {
                return SessionEffect::None;
            }
            self.expansions.remove(&path);
            self.refresh_rows();
            return SessionEffect::None;
        }
        let (state, cancellation) = ExpansionState::reading();
        self.expansions.insert(path.clone(), state);
        self.refresh_rows();
        SessionEffect::ScanDirectory(path, cancellation)
    }
}

#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;
