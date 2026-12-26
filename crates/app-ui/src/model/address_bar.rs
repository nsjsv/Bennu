use std::path::{Path, PathBuf};

use super::{BrowserPaneId, BrowserViewMode};

// 地址栏纯算法与共享状态（面包屑分段、编辑会话）
// 已下沉 bennu-theme 共享；这里 re-export 保持 crate 内引用路径不变。
// 共享层不带窗格概念（portal 永远单窗格），主程序的窗格归属走下方旁路。
pub(crate) use bennu_theme::address_bar::model::{
    AddressEditingSession, AddressEditingSessionId, AddressSuggestionRequest,
};

pub(crate) fn displayed_address_directory<'a>(
    current_dir: &'a Path,
    view_mode: BrowserViewMode,
    deepest_open_column_directory: Option<&'a PathBuf>,
) -> &'a Path {
    match view_mode {
        BrowserViewMode::Columns => deepest_open_column_directory
            .map(PathBuf::as_path)
            .unwrap_or(current_dir),
        BrowserViewMode::List | BrowserViewMode::Icons | BrowserViewMode::Gallery => current_dir,
    }
}

/// 主程序专属旁路：共享编辑会话不含窗格归属，归属窗格在这里与会话
/// 合并为单一字段——两者必须同生共死，拆成平行字段会留下失同步的口子。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PaneAddressEditingSession {
    pub(crate) pane_id: BrowserPaneId,
    pub(crate) session: AddressEditingSession,
    /// 要过几次整条路径选上、打字直接换掉：点空白处、按快捷键进来算一次，开着时再按又一次。打 `/`、`~` 跳进来
    /// 的是 0：那个字已经在框里，接着它往后打。
    pub(crate) select_all_requests: u64,
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;

    #[test]
    fn columns_display_the_deepest_open_directory() {
        let current_dir = Path::new("/workspace");
        let deepest_open_directory = PathBuf::from("/workspace/project/src");

        assert_eq!(
            displayed_address_directory(
                current_dir,
                BrowserViewMode::Columns,
                Some(&deepest_open_directory),
            ),
            deepest_open_directory
        );
    }

    #[test]
    fn list_view_ignores_column_open_directory() {
        let current_dir = Path::new("/workspace");
        let deepest_open_directory = PathBuf::from("/workspace/project/src");

        assert_eq!(
            displayed_address_directory(
                current_dir,
                BrowserViewMode::List,
                Some(&deepest_open_directory),
            ),
            current_dir
        );
    }

    #[test]
    fn icon_view_ignores_hidden_column_open_directory() {
        let current_dir = Path::new("/workspace");
        let deepest_open_directory = PathBuf::from("/workspace/project/src");

        assert_eq!(
            displayed_address_directory(
                current_dir,
                BrowserViewMode::Icons,
                Some(&deepest_open_directory),
            ),
            current_dir
        );
    }
}
