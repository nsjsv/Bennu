//! 多栏视图状态（访达式栏链）：栏 0 = 根 `listing`，栏 n>0 内容复用 `expansions[chain[n]]` 的扫描缓存，
//! `ScanDirectory` 按路径回填。选中、光标、悬停不在这里：它们按路径记在会话上，作用域是焦点栏
//! （见 selection 子模块）；焦点栏左边各栏“打开着的”那一行就是 `chain[n+1]`。

use std::path::{Path, PathBuf};

use bennu_theme::column_geometry::{ColumnEntryGeometry, COLUMN_PADDING};
use file_core::entry::{DirectoryEntry, FileKind};

use super::expansion::ExpansionState;
use super::keyboard_nav::PAGE_FALLBACK_ROWS;
use super::scrollbar::ScrollbarViewport;
use super::selection::SelectionGesture;
use super::thumbnails::VISIBLE_MARGIN_ROWS;
use super::{DirectoryListing, PickerSession, SessionEffect, SessionScrollRegion};

/// portal 固定基准档（主软件默认档 scale）。
pub(crate) const COLUMNS_SCALE: f32 = 1.0;
/// 固定可见栏数：超出横向滚动（prd）。
pub(crate) const VISIBLE_LANE_COUNT: usize = 3;
/// 栏最小宽度（prd）。
pub(crate) const MIN_LANE_WIDTH: f32 = 96.0;
/// 栏容器视口未测量（首帧探针未回）时的宽度估算基准。
const RAIL_FALLBACK_WIDTH: f32 = 720.0;

/// 多栏栏链。不变量：`chain[0]` == 会话目录；`focused < chain.len()`。
#[derive(Debug)]
pub(crate) struct ColumnsState {
    chain: Vec<PathBuf>,
    focused: usize,
}

impl ColumnsState {
    pub(crate) fn new(root: PathBuf) -> Self {
        Self {
            chain: vec![root],
            focused: 0,
        }
    }

    /// 导航/重进视图：栏链整体重置为新目录一栏。
    pub(crate) fn reset(&mut self, root: PathBuf) {
        *self = Self::new(root);
    }

    pub(crate) fn chain(&self) -> &[PathBuf] {
        &self.chain
    }

    pub(crate) fn focused(&self) -> usize {
        self.focused
    }

    /// 焦点栏目录（`target_directory` 的多栏取值）。
    pub(crate) fn focused_directory(&self) -> &Path {
        &self.chain[self.focused]
    }

    /// 截断 lane 右侧并追加 directory 为新栏；焦点随打开动作进入新栏
    /// （SaveFile 存进刚点开的目录 = 焦点栏目录）。
    fn open_lane(&mut self, lane: usize, directory: PathBuf) {
        self.chain.truncate(lane + 1);
        self.chain.push(directory);
        self.focused = lane + 1;
    }

    /// 截断 lane 右侧（点文件/非目录条目）；焦点留在本栏。
    fn truncate_after(&mut self, lane: usize) {
        self.chain.truncate(lane + 1);
        self.focused = self.focused.min(lane);
    }

    /// 焦点栏 = 最后一次点击/键盘所在栏；越界 lane 忽略。
    fn set_focus(&mut self, lane: usize) {
        if lane < self.chain.len() {
            self.focused = lane;
        }
    }
}

impl PickerSession {
    pub(crate) fn columns_chain(&self) -> &[PathBuf] {
        self.columns.chain()
    }

    /// 焦点栏序号（Tondo 版窗口用它决定光标落在哪一栏、横向滚到哪里）。
    pub(crate) fn columns_focused(&self) -> usize {
        self.columns.focused()
    }

    /// 栏内容源：栏 0 = 根 listing；栏 n>0 = 该栏目录的扫描缓存。
    fn column_source(&self, lane: usize) -> Option<&DirectoryListing> {
        let path = self.columns.chain().get(lane)?;
        if lane == 0 {
            Some(&self.listing)
        } else {
            self.expansions.get(path).map(|state| &state.listing)
        }
    }

    /// 栏条目（过滤/隐藏文件规则与列表同源，`is_allowed`）。
    pub(crate) fn column_entries_iter(&self, lane: usize) -> impl Iterator<Item = &DirectoryEntry> {
        let entries: &[DirectoryEntry] = match self.column_source(lane) {
            Some(DirectoryListing::Ready(entries)) => entries,
            _ => &[],
        };
        entries.iter().filter(|entry| self.is_allowed(entry))
    }

    /// 这一栏读完了（空的也算）。
    pub(crate) fn column_listed(&self, lane: usize) -> bool {
        matches!(self.column_source(lane), Some(DirectoryListing::Ready(_)))
    }

    pub(crate) fn column_entry_count(&self, lane: usize) -> usize {
        self.column_entries_iter(lane).count()
    }

    /// 强调色只归焦点栏：父层级被点开的目录行走 open_child 灰描边（主程序语义），
    /// 否则栏链每层都亮。
    pub(crate) fn columns_entry_highlighted(&self, lane: usize, path: &Path) -> bool {
        lane == self.columns.focused() && self.entry_highlighted(path)
    }

    /// 栏宽：横向栏容器视口宽 ÷ 可见栏数，最小 96（首帧按估算基准）。
    pub(crate) fn columns_lane_width(&self) -> f32 {
        let rail_width = self
            .scrollbar_viewport_for(&SessionScrollRegion::ColumnsRail)
            .map(|viewport| viewport.viewport_width)
            .filter(|width| *width > f32::EPSILON)
            .unwrap_or(RAIL_FALLBACK_WIDTH);
        (rail_width / VISIBLE_LANE_COUNT as f32).max(MIN_LANE_WIDTH)
    }

    // ---------- 指针 ----------

    /// 栏内条目点击：焦点移到这一栏（换栏先清掉旧栏的选中，选中集只在焦点栏），落点规则与列表同源；
    /// 文件夹在右边打开子栏（截掉原来右边的），文件截掉右边。
    pub(crate) fn columns_entry_clicked(
        &mut self,
        lane: usize,
        path: &Path,
        gesture: SelectionGesture,
    ) -> SessionEffect {
        let Some(is_directory) = self
            .column_entries_iter(lane)
            .find(|entry| entry.path() == path)
            .map(|entry| entry.followed_kind() == FileKind::Directory)
        else {
            return SessionEffect::None;
        };
        self.focus_lane(lane);
        self.land_on_entry(path, gesture);
        // Ctrl / Shift 点文件夹是在多选，不打开子栏（Finder 同），否则选中会跟着焦点跑到子栏里去。
        if is_directory && gesture == SelectionGesture::Replace {
            self.columns_open_child(lane, path.to_path_buf())
        } else {
            self.columns.truncate_after(lane);
            SessionEffect::None
        }
    }

    /// 一栏的列表认完的选中：焦点移到这一栏，选中照列表的规则；只选了刚点的一项、它是文件夹时在右边打开它（多选时
    /// 不开，和 Ctrl、Shift 点一样），别的截掉右边。
    pub(crate) fn columns_entries_chosen(
        &mut self,
        lane: usize,
        paths: Vec<PathBuf>,
        cursor: Option<PathBuf>,
    ) -> SessionEffect {
        let single = match (paths.as_slice(), cursor.as_deref()) {
            ([only], Some(cursor)) if only == cursor => Some(only.clone()),
            _ => None,
        };
        self.focus_lane(lane);
        self.choose_entries(paths, cursor);
        let opens = single.filter(|path| {
            self.column_entries_iter(lane)
                .any(|entry| entry.path() == path && entry.followed_kind() == FileKind::Directory)
        });
        match opens {
            Some(directory) => self.columns_open_child(lane, directory),
            None => {
                self.columns.truncate_after(lane);
                SessionEffect::None
            }
        }
    }

    /// 栏内双击 / 回车：文件夹打开子栏（不重置栏链），文件与列表同语义。
    pub(crate) fn columns_entry_double_clicked(
        &mut self,
        lane: usize,
        path: &Path,
    ) -> SessionEffect {
        let Some(entry) = self
            .column_entries_iter(lane)
            .find(|entry| entry.path() == path)
            .cloned()
        else {
            return SessionEffect::None;
        };
        if entry.followed_kind() == FileKind::Directory {
            return self.columns_open_child(lane, entry.path().to_path_buf());
        }
        self.focus_lane(lane);
        self.activate_file(&entry)
    }

    /// 换焦点栏：旧栏的选中和光标不跟过来。
    pub(super) fn focus_lane(&mut self, lane: usize) {
        if lane != self.columns.focused() {
            self.selection.clear();
            self.keyboard_nav.clear_cursor();
        }
        self.columns.set_focus(lane);
    }

    // ---------- 栏链 ----------

    /// 打开子栏：截断右侧 + 追加 + 注册扫描槽位（已有 Ready 缓存直接展示不重扫）。
    pub(crate) fn columns_open_child(&mut self, lane: usize, directory: PathBuf) -> SessionEffect {
        // 被替换/新增栏的旧视口缓存对新内容是错误几何，先失效。
        let old_lane_count = self.columns.chain().len();
        self.columns.open_lane(lane, directory.clone());
        self.invalidate_lane_viewports(lane + 1, old_lane_count.max(lane + 1));
        self.shown.forget_lanes_after(lane);
        self.refresh_rows();
        match self.expansions.get(&directory) {
            // 扫描已在途或已有内容：只收口横向滚动。
            Some(_) => SessionEffect::ScrollColumnsRailToEnd,
            None => {
                self.expansions.insert(
                    directory.clone(),
                    ExpansionState {
                        listing: DirectoryListing::Pending,
                        is_collapsing: false,
                        // 多栏没有展开动画：直接满进度，不挂帧时钟。
                        animation_progress: 1.0,
                    },
                );
                SessionEffect::ColumnScanAndReveal(directory)
            }
        }
    }

    fn invalidate_lane_viewports(&mut self, from: usize, until: usize) {
        for lane in from..until {
            self.scroll_viewports
                .remove(&SessionScrollRegion::ColumnsLane(lane));
        }
    }

    /// 导航后重置栏链：面包屑/侧边栏/后退前进/地址栏统一在 `enter_location` 收口到此。
    /// 回收站不显示成多栏，没有栏链可重置。
    pub(crate) fn columns_reset_for_navigation(&mut self) {
        let Some(root) = self.current_directory().map(Path::to_path_buf) else {
            return;
        };
        let old_lane_count = self.columns.chain().len();
        self.columns.reset(root);
        self.invalidate_lane_viewports(0, old_lane_count);
    }

    // ---------- 键盘 ----------

    pub(super) fn columns_page_rows(&self) -> isize {
        self.scrollbar_viewport_for(&SessionScrollRegion::ColumnsLane(self.columns.focused()))
            .map(|viewport| {
                (viewport.viewport_height
                    / ColumnEntryGeometry::for_scale(COLUMNS_SCALE).entry_scroll_height)
                    as isize
            })
            .unwrap_or(PAGE_FALLBACK_ROWS)
    }

    /// ←：焦点回父栏，落到打开原焦点栏的那个文件夹上（Finder 同：选文件夹时它就是选中项）。
    pub(crate) fn columns_backward(&mut self) -> SessionEffect {
        self.keyboard_nav.clear_type_ahead();
        let focused = self.columns.focused();
        if focused == 0 {
            return SessionEffect::None;
        }
        let opened = self.columns.focused_directory().to_path_buf();
        self.focus_lane(focused - 1);
        self.land_on_entry(&opened, SelectionGesture::Replace);
        self.columns_reveal_cursor()
    }

    /// →：进入焦点栏光标所在的文件夹；新栏第一项落光标（只是位置，选中仍按落点规则）。
    pub(crate) fn columns_forward(&mut self) -> SessionEffect {
        self.keyboard_nav.clear_type_ahead();
        let lane = self.columns.focused();
        let Some(directory) = self
            .keyboard_nav
            .cursor()
            .and_then(|cursor| {
                self.column_entries_iter(lane).find(|entry| {
                    entry.path() == cursor && entry.followed_kind() == FileKind::Directory
                })
            })
            .map(|entry| entry.path().to_path_buf())
        else {
            return SessionEffect::None;
        };
        let effect = self.columns_open_child(lane, directory.clone());
        let first = self
            .column_entries_iter(lane + 1)
            .next()
            .map(|entry| entry.path().to_path_buf());
        match first {
            Some(first) => self.keyboard_nav.place_cursor(&first),
            None => self.keyboard_nav.await_listing(directory),
        }
        effect
    }

    /// 一栏的内容到了：键盘 → 进来时光标在等它，就落到第一项。
    pub(super) fn columns_listing_arrived(&mut self, directory: &Path) {
        if !self.keyboard_nav.take_awaited_listing(directory) {
            return;
        }
        let lane = self.columns.focused();
        let first = (self.columns.focused_directory() == directory)
            .then(|| self.column_entries_iter(lane).next())
            .flatten()
            .map(|entry| entry.path().to_path_buf());
        if let Some(first) = first {
            self.keyboard_nav.place_cursor(&first);
        }
    }

    /// 栏内可见条目索引区间（缩略图调度用）：视口按栏行几何换算，
    /// 上下各留 VISIBLE_MARGIN_ROWS 行余量（与列表调度同一余量）。
    pub(crate) fn columns_visible_window(
        &self,
        lane: usize,
        viewport: &ScrollbarViewport,
    ) -> Option<(usize, usize)> {
        let count = self.column_entry_count(lane);
        if count == 0 {
            return None;
        }
        let geometry = ColumnEntryGeometry::for_scale(COLUMNS_SCALE);
        let stride = geometry.entry_scroll_height;
        // portal 逐行直渲染：首行起点 = padding 顶（无虚拟 spacer）。
        let top = f32::from(COLUMN_PADDING[0]);
        let first_row = (((viewport.offset_y - top) / stride).floor() as isize)
            .saturating_sub(VISIBLE_MARGIN_ROWS)
            .max(0) as usize;
        if first_row >= count {
            return None;
        }
        let last_row = ((((viewport.offset_y + viewport.viewport_height - top) / stride).ceil()
            as usize)
            .saturating_sub(1)
            .saturating_add(VISIBLE_MARGIN_ROWS as usize))
        .min(count - 1);
        if last_row < first_row {
            return None;
        }
        Some((first_row, last_row))
    }

    /// 光标滚入本栏视野：偏移贴边值写入会话缓存后交 main 层执行
    /// scroll_to（无视口缓存时跳过，探针回信后下一次移动即可跟随）。
    pub(super) fn columns_reveal_cursor(&mut self) -> SessionEffect {
        let lane = self.columns.focused();
        let Some(cursor) = self.keyboard_nav.cursor().and_then(|cursor| {
            self.column_entries_iter(lane)
                .position(|entry| entry.path() == cursor)
        }) else {
            return SessionEffect::None;
        };
        let Some(viewport) = self.scrollbar_viewport_for(&SessionScrollRegion::ColumnsLane(lane))
        else {
            return SessionEffect::None;
        };
        let geometry = ColumnEntryGeometry::for_scale(COLUMNS_SCALE);
        // portal 逐行直渲染（无虚拟 spacer）：首行起点 = padding 顶。
        let top = f32::from(COLUMN_PADDING[0]) + cursor as f32 * geometry.entry_scroll_height;
        let bottom = top + geometry.entry_height;
        let target = if top < viewport.offset_y {
            top
        } else if bottom > viewport.offset_y + viewport.viewport_height {
            bottom - viewport.viewport_height
        } else {
            return SessionEffect::None;
        };
        let clamped = target.clamp(
            0.0,
            (viewport.content_height - viewport.viewport_height).max(0.0),
        );
        self.record_keyboard_lane_scroll(lane, clamped);
        // 偏移突变让新行进入可见区间：与滚动路径同源补排缩略图。
        self.schedule_visible_thumbnails();
        SessionEffect::ScrollColumnLaneTo {
            lane,
            offset_y: clamped,
        }
    }
}
