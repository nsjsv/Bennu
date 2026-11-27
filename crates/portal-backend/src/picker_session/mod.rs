//! 每个选择窗口的核心状态机：目录导航（含历史栈）、条目选择、目录原地
//! 展开（访达列表语义）、SaveFile 命名与覆盖确认、地址栏编辑。不触碰
//! iced 类型，效果以 `SessionEffect` 输出由上层翻译执行，保证逻辑可
//! 脱离窗口环境单测。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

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
mod effects;
mod expansion;
mod keyboard_nav;
mod messages;
mod picker_location;
pub(crate) mod scan;
pub(crate) mod scrollbar;
mod selection;
mod sidebar;
pub(crate) mod thumbnails;
mod view_mode;

/// 多栏栏几何常量再导出：view 层与 columns 子模块同源。
pub(crate) use columns::{COLUMNS_SCALE, MIN_LANE_WIDTH};

/// 行几何唯一真值再导出：view 层行高/间距与各子模块同源（模块本身
/// 保持私有，只放行这两个常量）。
pub(crate) use expansion::{LIST_ROW_HEIGHT, LIST_ROW_SPACING};
pub(crate) use scan::{scan_location, DirectoryListing, DirectoryScanResult};
use scrollbar::ScrollbarViewport;
pub(crate) use scrollbar::SessionScrollRegion;
pub(crate) use sidebar::{load_sidebar_data, PickerSidebarState, SidebarEntryId};

pub(crate) use address_editing::PathSuggestionDirection;
use columns::ColumnsState;
pub(crate) use effects::SessionEffect;
use expansion::ExpansionState;
use keyboard_nav::KeyboardNavState;
pub(crate) use messages::SessionMessage;
pub(crate) use picker_location::PickerLocation;
pub(crate) use view_mode::{PickerViewMode, ICON_GRID_EDGE};

pub(crate) use expansion::PickerRow;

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
    selection: Vec<usize>,
    selection_anchor: Option<usize>,
    /// 指针悬停的行索引；导航/刷新后必须重新验证或清空。
    hovered_index: Option<usize>,
    /// 键盘列表导航状态（光标行 + type-ahead 缓冲），见子模块。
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
    /// 用户选的视图（列表/大图/多栏），跨窗口记忆的也是它；实际显示方式见
    /// `view_mode()`。
    chosen_view_mode: PickerViewMode,
    /// 多栏视图状态（栏链/焦点栏/逐栏光标选中），语义见 columns 子模块。
    columns: ColumnsState,
    /// 视图切换后待揭示的主选中项：切换瞬间视口缓存仍是旧视图几何，
    /// 推迟到 List 探针回信（新几何就位）再滚动；按路径记，行集已变则丢弃。
    pending_view_switch_reveal: Option<PathBuf>,
    /// 文件夹预览里双击的文件：进入它所在的文件夹，列表载好后对它做一次双击。
    pending_preview_activation: Option<PathBuf>,
    reply: Option<oneshot::Sender<PickerResolution>>,
}

impl PickerSession {
    pub(crate) fn new(
        invocation_spec: &PickerRequestSpec,
        request_path: String,
        start_directory: PathBuf,
        view_mode: PickerViewMode,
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
            selection: Vec::new(),
            selection_anchor: None,
            hovered_index: None,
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
            sidebar: PickerSidebarState::default(),
            thumbnails: thumbnails::SessionThumbnailState::new(::thumbnails::thumbnail_cache_dir()),
            chosen_view_mode: view_mode,
            columns: ColumnsState::new(start_directory),
            pending_view_switch_reveal: None,
            pending_preview_activation: None,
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

    /// 选中集直读：仅测试断言用；视图高亮走 row_highlighted（选中∪光标）。
    #[cfg(test)]
    pub(crate) fn selection(&self) -> &[usize] {
        &self.selection
    }

    /// 空格预览的目标行（主软件 `selected` 的对齐物）：最后交互行——
    /// 单击/键盘光标都落锚；悬停不作依据（纯键盘操作没有悬停）。
    /// 运行时预览目标唯一读取口是 view_mode 子模块的
    /// `preview_target_entry`；本行号查询仅测试断言用。
    #[cfg(test)]
    pub(crate) fn primary_selected_row(&self) -> Option<usize> {
        self.selection_anchor
            .filter(|&index| index < self.rows.len())
    }

    pub(crate) fn hovered_index(&self) -> Option<usize> {
        self.hovered_index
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
            PickerKind::OpenFile { .. } => "打开".to_string(),
            PickerKind::SaveFile { .. } | PickerKind::SaveFiles { .. } => {
                if self.overwrite_targets.is_empty() {
                    "保存".to_string()
                } else {
                    "覆盖".to_string()
                }
            }
        }
    }

    /// 确认按钮是否可点：保存要有目标目录，回收站不是目录，不能保存进去。
    pub(crate) fn can_confirm(&self) -> bool {
        match &self.kind {
            PickerKind::OpenFile { .. } => !self.selected_paths().is_empty(),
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
                self.apply_scan(*result);
                match self.activate_pending_preview_entry() {
                    Some(SessionEffect::None) | None => {
                        // 扫描回填改变列表/面包屑内容高度：核实滚动条溢出。
                        SessionEffect::VerifyScrollbarLayout
                    }
                    Some(effect) => effect,
                }
            }
            SessionMessage::PreviewEntryOpened { path, kind } => {
                self.open_previewed_entry(path, kind)
            }
            SessionMessage::EntryClicked { index, ctrl, shift } => {
                self.click_entry(index, ctrl, shift);
                SessionEffect::None
            }
            SessionMessage::EntryDoubleClicked { index } => self.activate_entry(index),
            SessionMessage::EntryExpandToggled { index } => self.toggle_expansion(index),
            SessionMessage::NavigateUp => self.navigate_up(),
            SessionMessage::NavigateBack => self.navigate_back(),
            SessionMessage::NavigateForward => self.navigate_forward(),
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
            SessionMessage::DismissPressed => self.finish_cancelled(),
            SessionMessage::OverwriteDeclined => {
                self.overwrite_targets.clear();
                SessionEffect::None
            }
            SessionMessage::FilterSelectionIgnored => SessionEffect::None,
            SessionMessage::EntryHovered { index } => {
                // 悬停索引必须落在当前行列表内，防止刷新后的越界高亮。
                self.hovered_index = index.filter(|&index| index < self.rows.len());
                SessionEffect::None
            }
            SessionMessage::SelectAllPressed => {
                self.select_all();
                SessionEffect::None
            }
            SessionMessage::ListCursorMoved { delta } => self.move_list_cursor(delta),
            SessionMessage::ListCursorJumped { to_end } => self.jump_list_cursor(to_end),
            SessionMessage::ListPageMoved { pages } => self.move_list_page(pages),
            SessionMessage::ViewModeSelected { mode } => self.select_view_mode(mode),
            SessionMessage::ColumnEntryClicked {
                lane,
                index,
                ctrl,
                shift,
            } => self.columns_entry_clicked(lane, index, ctrl, shift),
            SessionMessage::ColumnEntryDoubleClicked { lane, index } => {
                self.columns_entry_double_clicked(lane, index)
            }
            SessionMessage::ColumnEntryHovered { lane, index } => {
                self.columns_set_hovered(lane, index);
                SessionEffect::None
            }
            SessionMessage::ColumnsBackwardRequested => self.columns_backward(),
            SessionMessage::ColumnsForwardRequested => self.columns_forward(),
            SessionMessage::TypeAheadChar { ch } => self.push_type_ahead_char(ch),
            SessionMessage::TypeAheadReset => {
                self.reset_type_ahead();
                SessionEffect::None
            }
            SessionMessage::AddressEditingStarted => self.begin_address_editing(),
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
            SessionMessage::ThumbnailReady { request, outcome } => {
                self.accept_thumbnail_ready(request, outcome);
                SessionEffect::None
            }
            SessionMessage::SidebarDataLoaded(data) => self.accept_sidebar_data(*data),
            SessionMessage::SidebarLocationPressed { path } => self.sidebar_location_pressed(path),
            SessionMessage::SidebarTrashPressed => self.sidebar_trash_pressed(),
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
            match outcome {
                Ok(scan) => {
                    self.listing = DirectoryListing::Ready(scan.entries);
                    self.selection.clear();
                    self.selection_anchor = None;
                }
                Err(details) => {
                    self.listing = DirectoryListing::Failed(details);
                    self.selection.clear();
                    self.selection_anchor = None;
                }
            }
            self.refresh_rows();
            return;
        }
        // 展开节点扫描：结果按路径回填；失败的展开自动收起。
        let PickerLocation::Directory(directory) = location else {
            return;
        };
        if let Some(state) = self.expansions.get_mut(&directory) {
            match outcome {
                Ok(scan) => state.listing = DirectoryListing::Ready(scan.entries),
                Err(_) => {
                    self.expansions.remove(&directory);
                }
            }
            self.refresh_rows();
        }
        // 既非根也非展开目标（已收起/已导航）：丢弃迟到结果。
    }

    /// 扁平化行列表的唯一重建点：根条目与展开子级在此统一过过滤规则，
    /// 选中/悬停索引在行数变化后重新验证。
    fn refresh_rows(&mut self) {
        self.rows.clear();
        if let DirectoryListing::Ready(entries) = &self.listing {
            let allowed: Vec<DirectoryEntry> = entries
                .iter()
                .filter(|entry| self.is_allowed(entry))
                .cloned()
                .collect();
            self.append_rows(&allowed, 0);
        }
        self.selection.retain(|&index| index < self.rows.len());
        self.hovered_index = self.hovered_index.filter(|&index| index < self.rows.len());
        // 键盘光标与悬停同规则：行集变化后必须重新验证，越界回退到
        // 最近合法行（空列表清空）。
        self.keyboard_nav.revalidate_cursor(self.rows.len());
        if self.view_mode() == PickerViewMode::Columns {
            // 多栏：行集重建同样要重验逐栏光标/选中/悬停索引。
            self.columns_revalidate_lane_indices();
        }
        self.sync_row_animation();
        // 行集重建即重算可见区间：扫描回填/展开/过滤都在此触发缩略图
        // 请求的积攒，main 层随后 drain 发起。
        self.schedule_visible_thumbnails();
    }

    fn is_allowed(&self, entry: &DirectoryEntry) -> bool {
        self.active_filter.entry_allowed(
            &entry.name().to_string_lossy(),
            entry.kind(),
            entry.is_hidden(),
        )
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
    fn toggle_expansion(&mut self, index: usize) -> SessionEffect {
        let Some(row) = self.rows.get(index) else {
            return SessionEffect::None;
        };
        if row.entry.kind() != FileKind::Directory {
            return SessionEffect::None;
        }
        let path = row.entry.path().to_path_buf();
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

    /// 进入位置：派生状态（选中、锚点、悬停、展开、地址编辑）的统一
    /// 清理点。历史栈由调用方负责记录。
    fn enter_location(&mut self, location: PickerLocation) -> SessionEffect {
        self.location = location;
        self.listing = DirectoryListing::Pending;
        self.expansions.clear();
        self.rows.clear();
        // 列表内容整体更换：旧视口缓存对新目录是错误几何，不清会让
        // ScanReady 按旧 offset 对新目录错误区间入队；清掉等探针回信
        // （NavigateDirectory 附带布局探针）重填。
        self.scroll_viewports.remove(&SessionScrollRegion::List);
        self.selection.clear();
        self.selection_anchor = None;
        self.hovered_index = None;
        // 键盘光标与 type-ahead 缓冲随目录作废。
        self.keyboard_nav.reset();
        // 多栏视图：导航即重置栏链为新目录一栏（面包屑/侧边栏/后退
        // 前进/地址栏导航统一经此处收口，prd R9）。
        self.columns_reset_for_navigation();
        // 在途/排队请求作废：迟到回信按 key 找不到在途记录即丢弃；就绪
        // 表保留（返回原目录即时显示）。
        self.thumbnails.clear_pending();
        // 编辑中导航（双击目录/侧键/↑←→）必须走 cancel 而不是裸清空
        // 会话：裸清空会让进行中的过渡停在 target=1.0 永不被回收，
        // 面包屑层 opacity=0 地址栏永久空白，且该态下 Esc 会直接关窗。
        // cancel 无会话时是 no-op，与主软件 navigate_to 首行的
        // cancel_address_editing 同一收口。
        self.cancel_address_editing();
        self.pending_preview_activation = None;
        SessionEffect::NavigateLocation(self.location.clone())
    }

    /// 文件夹预览里双击了一项：文件夹直接进入；文件进入它所在的文件夹，列表载好后
    /// 对它做一次双击——选择模式、过滤规则都按列表的来（被过滤掉的就只是进去）。
    fn open_previewed_entry(&mut self, path: PathBuf, kind: FileKind) -> SessionEffect {
        if kind == FileKind::Directory {
            return self.begin_navigation(PickerLocation::Directory(path));
        }
        let Some(parent) = path.parent().map(Path::to_path_buf) else {
            return SessionEffect::None;
        };
        let effect = self.begin_navigation(PickerLocation::Directory(parent));
        self.pending_preview_activation = Some(path);
        match effect {
            // 已经在那个文件夹里：列表是现成的，马上双击。
            SessionEffect::None => self
                .activate_pending_preview_entry()
                .unwrap_or(SessionEffect::None),
            effect => effect,
        }
    }

    fn activate_pending_preview_entry(&mut self) -> Option<SessionEffect> {
        if !matches!(self.listing, DirectoryListing::Ready(_)) {
            return None;
        }
        let path = self.pending_preview_activation.take()?;
        if self.view_mode() == PickerViewMode::Columns {
            let index = self
                .column_entries_iter(0)
                .position(|entry| entry.path() == path)?;
            return Some(self.columns_entry_double_clicked(0, index));
        }
        let index = self.rows.iter().position(|row| row.entry.path() == path)?;
        Some(self.activate_entry(index))
    }

    /// 导航到新位置：记录历史（截断前进分支）并进入。
    fn begin_navigation(&mut self, location: PickerLocation) -> SessionEffect {
        if location == self.location {
            return SessionEffect::None;
        }
        self.history.truncate(self.history_position + 1);
        self.history.push(location.clone());
        self.history_position = self.history.len() - 1;
        self.enter_location(location)
    }

    fn navigate_back(&mut self) -> SessionEffect {
        if self.history_position == 0 {
            return SessionEffect::None;
        }
        self.history_position -= 1;
        let target = self.history[self.history_position].clone();
        self.enter_location(target)
    }

    fn navigate_forward(&mut self) -> SessionEffect {
        if self.history_position + 1 >= self.history.len() {
            return SessionEffect::None;
        }
        self.history_position += 1;
        let target = self.history[self.history_position].clone();
        self.enter_location(target)
    }

    fn navigate_up(&mut self) -> SessionEffect {
        // 回收站不是目录，没有上级。
        let Some(parent) = self
            .current_directory()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
        else {
            return SessionEffect::None;
        };
        self.begin_navigation(PickerLocation::Directory(parent))
    }
}

#[cfg(test)]
mod tests;
