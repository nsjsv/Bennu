//! 右键文件弹出的菜单：在哪弹的、对着什么、删到哪里去。

use std::path::PathBuf;

use super::context_menu_layout::SelectionMenuAvailability;

/// 文件区菜单在哪儿打开：文件夹里能粘贴、新建；搜索结果里没有落点，多一项「打开所在
/// 文件夹」。
use super::FileDeleteAction;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileMenuPlace {
    Folder,
    SearchResults,
    /// 以管理员身份看着的文件夹。
    Administrator,
}

/// 菜单打在什么上：「计算校验」只给文件，「加入收藏夹」只给还没收藏的文件夹。
/// 空白处菜单没有目标，按文件记（只有条目菜单看它）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileMenuTargetKind {
    File,
    Folder,
    FavoriteFolder,
}

impl FileMenuTargetKind {
    pub(crate) fn is_directory(self) -> bool {
        self != Self::File
    }
}

#[derive(Debug, Clone)]
pub(crate) struct FileContextMenuState {
    pub(crate) place: FileMenuPlace,
    pub(crate) target: Option<PathBuf>,
    pub(crate) target_kind: FileMenuTargetKind,
    pub(crate) paste_directory: PathBuf,
    pub(crate) selection: SelectionMenuAvailability,
    pub(crate) delete_action: FileDeleteAction,
    /// 打开菜单时按 pane 视图模式求值的分组方式入口门控
    /// （仅空白菜单为真）；渲染层只读该结果，不再感知视图模式。
    pub(crate) grouping_entry_visible: bool,
    /// 选中的里面有压缩包：解压那一组才出现。
    pub(crate) some_archives: bool,
    /// 菜单发起位置在压缩包内部（含包根）：条目菜单切换为只读子集。
    pub(crate) inside_archive: bool,
    /// 打开菜单那一刻适用于这一批的自定义动作和服务菜单。
    pub(crate) actions: crate::actions::ApplicableActions,
    /// 「标签」子菜单要的：这一批是哪些、各有什么标签、已知标签和颜色。
    pub(crate) tags: crate::app::tags::MenuTags,
}
