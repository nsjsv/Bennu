//! 位置之间的移动：进入位置（派生状态的统一清理点）、历史前后、上级，文件夹预览里双击的文件。

use std::path::{Path, PathBuf};

use file_core::entry::FileKind;

/// 进一个文件夹以后，列表载好时要落到的条目。
#[derive(Debug)]
pub(crate) enum PendingLanding {
    /// 当它被双击（文件夹预览里双击、地址栏输了文件路径）。
    Activate(PathBuf),
    /// 选中它们（拖进来的文件）。
    Select(Vec<PathBuf>),
}

use super::{
    DirectoryListing, PickerLocation, PickerSession, PickerViewMode, SessionEffect,
    SessionScrollRegion,
};

impl PickerSession {
    /// 进入位置：派生状态（选中、锚点、悬停、展开、地址编辑）的统一
    /// 清理点。历史栈由调用方负责记录。
    pub(super) fn enter_location(&mut self, location: PickerLocation) -> SessionEffect {
        self.location = location;
        self.listing = DirectoryListing::Pending;
        self.expansions.clear();
        self.rows.clear();
        // 列表内容整体更换：旧视口缓存对新目录是错误几何，不清会让
        // ScanReady 按旧 offset 对新目录错误区间入队；清掉等探针回信
        // （NavigateDirectory 附带布局探针）重填。
        self.scroll_viewports.remove(&SessionScrollRegion::List);
        self.selection.clear();
        self.hovered = None;
        self.marquee = None;
        self.context_menu = None;
        self.rename_draft = None;
        // 键盘光标与 type-ahead 缓冲随目录作废。
        self.keyboard_nav.reset();
        // 多栏视图：导航即重置栏链为新目录一栏（面包屑/侧边栏/后退
        // 前进/地址栏导航统一经此处收口，prd R9）。
        self.columns_reset_for_navigation();
        // 在途/排队请求作废：迟到回信按 key 找不到在途记录即丢弃；就绪
        // 表保留（返回原目录即时显示）。
        self.thumbnails.clear_pending();
        self.shown.clear();
        // 编辑中导航（双击目录/侧键/↑←→）必须走 cancel 而不是裸清空
        // 会话：裸清空会让进行中的过渡停在 target=1.0 永不被回收，
        // 面包屑层 opacity=0 地址栏永久空白，且该态下 Esc 会直接关窗。
        // cancel 无会话时是 no-op，与主软件 navigate_to 首行的
        // cancel_address_editing 同一收口。
        self.cancel_address_editing();
        self.new_folder = None;
        self.pending_landing = None;
        self.sync_search_with_location();
        SessionEffect::NavigateLocation(self.location.clone())
    }

    /// 在别处打开了一项（文件夹预览里双击、地址栏输了文件路径）：文件夹直接进入；文件进入它所在的
    /// 文件夹，列表载好后对它做一次双击——选择模式、过滤规则都按列表的来（被过滤掉的就只是进去）。
    pub(super) fn open_in_containing_folder(
        &mut self,
        path: PathBuf,
        kind: FileKind,
    ) -> SessionEffect {
        if kind == FileKind::Directory {
            return self.begin_navigation(PickerLocation::Directory(path));
        }
        let Some(parent) = path.parent().map(Path::to_path_buf) else {
            return SessionEffect::None;
        };
        self.land_in(parent, PendingLanding::Activate(path))
    }

    /// 进 `folder`，列表载好后落到那些条目上（已经在那里就马上落）。
    pub(super) fn land_in(&mut self, folder: PathBuf, landing: PendingLanding) -> SessionEffect {
        let effect = self.begin_navigation(PickerLocation::Directory(folder));
        self.pending_landing = Some(landing);
        match effect {
            SessionEffect::None => self.land_pending().unwrap_or(SessionEffect::None),
            effect => effect,
        }
    }

    /// 列表载好了：做等着做的那件事。
    pub(super) fn land_pending(&mut self) -> Option<SessionEffect> {
        if !matches!(self.listing, DirectoryListing::Ready(_)) {
            return None;
        }
        match self.pending_landing.take()? {
            PendingLanding::Activate(path) if self.view_mode() == PickerViewMode::Columns => {
                Some(self.columns_entry_double_clicked(0, &path))
            }
            PendingLanding::Activate(path) => Some(self.activate_entry(&path)),
            PendingLanding::Select(paths) => Some(self.select_landed(&paths)),
        }
    }

    /// 导航到新位置：记录历史（截断前进分支）并进入。
    pub(super) fn begin_navigation(&mut self, location: PickerLocation) -> SessionEffect {
        if location == self.location {
            return SessionEffect::None;
        }
        self.history.truncate(self.history_position + 1);
        self.history.push(location.clone());
        self.history_position = self.history.len() - 1;
        self.enter_location(location)
    }

    pub(super) fn navigate_back(&mut self) -> SessionEffect {
        if self.history_position == 0 {
            return SessionEffect::None;
        }
        self.history_position -= 1;
        let target = self.history[self.history_position].clone();
        self.enter_location(target)
    }

    pub(super) fn navigate_forward(&mut self) -> SessionEffect {
        if self.history_position + 1 >= self.history.len() {
            return SessionEffect::None;
        }
        self.history_position += 1;
        let target = self.history[self.history_position].clone();
        self.enter_location(target)
    }

    pub(super) fn navigate_up(&mut self) -> SessionEffect {
        // 搜索结果的上级是搜的那个文件夹；回收站、侧栏的标签和智能文件夹没有上级。
        let target = match &self.location {
            PickerLocation::Directory(directory) => directory.parent().map(Path::to_path_buf),
            PickerLocation::Trash | PickerLocation::Search(_) => {
                self.location.base_directory().map(Path::to_path_buf)
            }
        };
        match target {
            Some(target) => self.begin_navigation(PickerLocation::Directory(target)),
            None => SessionEffect::None,
        }
    }

    pub(super) fn navigate_home(&mut self) -> SessionEffect {
        let home = self.home_dir.clone();
        self.begin_navigation(PickerLocation::Directory(home))
    }
}
