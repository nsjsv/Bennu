//! 多栏视图状态（栏链）：栏 0 = 根 `listing`，栏 n>0 内容复用 `expansions[chain[n]]` 的扫描缓存，
//! 结果按路径回填。选中、光标不在这里：它们记在会话上，作用域是焦点栏（见 selection 子模块）；
//! 焦点栏左边各栏“打开着的”那一行就是 `chain[n+1]`。每栏显示着的条目是会话的 `lists[n]`。

use std::path::{Path, PathBuf};

use file_core::entry::FileKind;
use tondo_ui::{Selection, Settled};

use super::entry_list::{EntryList, PickerRow};
use super::expansion::ExpansionState;
use super::selection::SelectionGesture;
use super::{DirectoryListing, PickerSession, SessionEffect};

/// 固定可见栏数：超出横向滚动（prd）。
pub(crate) const VISIBLE_LANE_COUNT: usize = 3;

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

    /// 截断 lane 右侧。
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
    pub(crate) fn column_source(&self, lane: usize) -> &DirectoryListing {
        match lane {
            0 => &self.listing,
            _ => &self.expansions[&self.columns.chain[lane]].listing,
        }
    }

    /// 第 `lane` 栏显示着的条目。
    pub(crate) fn lane_rows(&self, lane: usize) -> &[PickerRow] {
        &self.lists[lane].rows
    }

    /// 第 `lane` 栏里亮着的：强调色只归焦点栏（选中的和光标），别的栏亮右边开着的那个文件夹。
    pub(crate) fn lane_chosen(&self, lane: usize) -> Selection {
        let lit = match lane == self.columns.focused() {
            true => {
                let cursor = self.selection.cursor().map(|row| row..row + 1);
                self.selection
                    .ranges()
                    .iter()
                    .cloned()
                    .chain(cursor)
                    .collect()
            }
            false => Vec::new(),
        };
        if lit.is_empty() {
            let opened = self.lists[lane].opened.map(|row| row..row + 1);
            return Selection::new(opened.into_iter().collect(), None, None);
        }
        Selection::new(lit, self.selection.anchor(), self.selection.cursor())
    }

    // ---------- 指针 ----------

    /// 一栏的列表认完的选中：焦点移到这一栏，选中照列表的规则。右边的栏先不动：可能是在拉框，也可能按着 Ctrl、Shift
    /// 选好几个。
    pub(crate) fn columns_entries_chosen(&mut self, lane: usize, chosen: Selection) {
        self.focus_lane(lane);
        self.choose(chosen);
    }

    /// 第 `lane` 栏的选中定下来了：落在文件夹上就在右边打开它，别的截掉右边。点开的走进去（存进刚点开的文件夹 = 焦点栏的
    /// 文件夹）；方向键挪到的只打开给人看，接着按还在这一栏里挪。
    pub(super) fn columns_choice_settled(&mut self, lane: usize, how: Settled) -> SessionEffect {
        self.focus_lane(lane);
        let folder = self
            .selection
            .cursor()
            .filter(|row| self.lists[lane].entry(*row).followed_kind() == FileKind::Directory);
        match (folder, how) {
            (Some(row), Settled::Clicked) => self.columns_open_child(lane, row),
            (Some(row), Settled::Stepped) => self.open_beside(lane, row),
            (None, Settled::Clicked | Settled::Stepped) => {
                self.close_lanes_after(lane);
                self.lists[lane].opened = None;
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
        let Some(row) = self.lists[lane].position(path) else {
            return SessionEffect::None;
        };
        if self.lists[lane].entry(row).followed_kind() == FileKind::Directory {
            return self.columns_open_child(lane, row);
        }
        self.focus_lane(lane);
        self.activate_file(row)
    }

    /// 换焦点栏：旧栏的选中和光标不跟过来。
    pub(super) fn focus_lane(&mut self, lane: usize) {
        if lane != self.columns.focused() {
            self.selection = Selection::default();
        }
        self.columns.set_focus(lane);
    }

    // ---------- 栏链 ----------

    /// 走进第 `lane` 栏第 `row` 行的文件夹：在右边打开它，焦点过去。
    pub(crate) fn columns_open_child(&mut self, lane: usize, row: usize) -> SessionEffect {
        let effect = self.open_beside(lane, row);
        self.focus_lane(lane + 1);
        effect
    }

    /// 第 `lane` 栏右边换成它第 `row` 行的文件夹，焦点不动。
    fn open_beside(&mut self, lane: usize, row: usize) -> SessionEffect {
        let directory = self.lists[lane].entry(row).path().to_path_buf();
        if self.columns.chain.get(lane + 1) == Some(&directory) {
            self.close_lanes_after(lane + 1);
            self.lists[lane + 1].opened = None;
            return SessionEffect::None;
        }
        self.close_lanes_after(lane);
        self.columns.chain.push(directory.clone());
        self.lists[lane].opened = Some(row);
        self.lists.push(EntryList::default());
        let (state, cancellation) = ExpansionState::reading();
        self.expansions.insert(directory.clone(), state);
        SessionEffect::ScanDirectory(directory, cancellation)
    }

    /// `lane` 右边的栏没了：读到的内容、对着它们弹的菜单都不留。
    fn close_lanes_after(&mut self, lane: usize) {
        self.columns.truncate_after(lane);
        self.shown.forget_lanes_after(lane);
        self.lists.truncate(lane + 1);
        let open = &self.columns.chain;
        self.expansions
            .retain(|directory, _| open.contains(directory));
        self.pointed_menu
            .take_if(|menu| menu.lane.is_some_and(|pointed| pointed > lane));
    }

    /// 导航后重置栏链：面包屑/侧边栏/后退前进/地址栏统一在 `enter_location` 收口到此。
    /// 回收站不显示成多栏，没有栏链可重置。
    pub(crate) fn columns_reset_for_navigation(&mut self) {
        let Some(root) = self.current_directory().map(Path::to_path_buf) else {
            return;
        };
        self.columns.reset(root);
    }

    // ---------- 键盘 ----------

    /// ←：焦点回父栏，落到打开原焦点栏的那个文件夹上（选文件夹时它就是选中项）。
    pub(crate) fn columns_backward(&mut self) -> SessionEffect {
        self.keyboard_nav.clear_type_ahead();
        let focused = self.columns.focused();
        if focused == 0 {
            return SessionEffect::None;
        }
        self.focus_lane(focused - 1);
        if let Some(opened) = self.scope().opened {
            self.land_on_row(opened, SelectionGesture::Replace);
        }
        SessionEffect::None
    }

    /// →：进入焦点栏光标所在的文件夹；新栏第一项落光标（只是位置，选中仍按落点规则）。
    pub(crate) fn columns_forward(&mut self) -> SessionEffect {
        self.keyboard_nav.clear_type_ahead();
        let lane = self.columns.focused();
        let Some(row) = self
            .selection
            .cursor()
            .filter(|row| self.lists[lane].entry(*row).followed_kind() == FileKind::Directory)
        else {
            return SessionEffect::None;
        };
        let effect = self.columns_open_child(lane, row);
        match self.scope().rows.is_empty() {
            false => self.put_cursor_on_first(),
            true => {
                let directory = self.columns.focused_directory().to_path_buf();
                self.keyboard_nav.await_listing(directory);
            }
        }
        effect
    }

    /// 一栏的内容到了：键盘 → 进来时光标在等它，就落到第一项。
    pub(super) fn columns_listing_arrived(&mut self, directory: &Path) {
        if !self.keyboard_nav.take_awaited_listing(directory) {
            return;
        }
        if self.columns.focused_directory() == directory && !self.scope().rows.is_empty() {
            self.put_cursor_on_first();
        }
    }
}
