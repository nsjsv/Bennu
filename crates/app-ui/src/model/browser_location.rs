use std::path::{Path, PathBuf};

use desktop_linux::NetworkNeighborhood;

use super::search::{SearchWorkspaceSessionId, SearchWorkspaceState};

/// 标签正在看的位置。回收站、搜索结果和局域网不是目录、没有路径：需要真实目录的代码只能经
/// [`BrowserLocation::directory`] 拿到。一次搜索的全部状态（词、筛选、在途请求、结果
/// 详情）就是这个位置本身，随标签走。局域网里的一处只记是哪一处，列出来的电脑、共享几个
/// 标签共用（`FileBrowser::network_neighborhoods`）。
///
/// 以管理员身份看的文件夹是真实路径，但我们自己读写不了它，只能经 GVfs 的 admin 后端：所以它
/// 也不是 `directory()`，按路径读写的代码碰不到它，要支持的操作各自经 admin 后端做。
#[derive(Debug, Clone)]
pub(crate) enum BrowserLocation {
    Directory(PathBuf),
    Trash,
    Search(Box<SearchWorkspaceState>),
    Network(NetworkNeighborhood),
    Administrator(PathBuf),
}

/// 位置的身份：缩略图分组、视口归属、相等比较只认它。搜索按会话号区分。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum LocationKey {
    Directory(PathBuf),
    Trash,
    Search(SearchWorkspaceSessionId),
    Network(NetworkNeighborhood),
    Administrator(PathBuf),
}

impl BrowserLocation {
    pub(crate) fn directory(&self) -> Option<&Path> {
        match self {
            Self::Directory(directory) => Some(directory),
            Self::Trash | Self::Search(_) | Self::Network(_) | Self::Administrator(_) => None,
        }
    }

    pub(crate) fn key(&self) -> LocationKey {
        match self {
            Self::Directory(directory) => LocationKey::Directory(directory.clone()),
            Self::Trash => LocationKey::Trash,
            Self::Search(search) => LocationKey::Search(search.session_id()),
            Self::Network(place) => LocationKey::Network(place.clone()),
            Self::Administrator(directory) => LocationKey::Administrator(directory.clone()),
        }
    }

    /// 外面各层（上一级、再上一级……）的身份。
    pub(crate) fn outer_keys(&self) -> Vec<LocationKey> {
        let above = |directory: &Path, key: fn(PathBuf) -> LocationKey| {
            let outer = directory.ancestors().skip(1);
            outer.map(|outer| key(outer.to_path_buf())).collect()
        };
        match self {
            Self::Directory(directory) => above(directory, LocationKey::Directory),
            Self::Administrator(directory) => above(directory, LocationKey::Administrator),
            Self::Network(place) if !place.is_whole_network() => {
                vec![LocationKey::Network(NetworkNeighborhood::whole_network())]
            }
            Self::Network(_) | Self::Trash | Self::Search(_) => Vec::new(),
        }
    }

    pub(crate) fn network_neighborhood(&self) -> Option<&NetworkNeighborhood> {
        match self {
            Self::Network(place) => Some(place),
            Self::Directory(_) | Self::Trash | Self::Search(_) | Self::Administrator(_) => None,
        }
    }

    /// 以管理员身份看着的文件夹。
    pub(crate) fn administrator_directory(&self) -> Option<&Path> {
        match self {
            Self::Administrator(directory) => Some(directory),
            Self::Directory(_) | Self::Trash | Self::Search(_) | Self::Network(_) => None,
        }
    }

    /// 条目能否在原地展开：展开要挂在一个文件夹下，只有文件夹位置有。
    pub(crate) fn expands_entries_in_place(&self) -> bool {
        matches!(self, Self::Directory(_))
    }

    /// 列表里的文件夹数不数里面有几项（按路径去读）。回收站里的不数；以管理员身份看着的我们按
    /// 路径读不了。
    pub(crate) fn counts_folder_items(&self) -> bool {
        !matches!(self, Self::Trash | Self::Administrator(_))
    }

    /// 文件夹条目是不是能打开、能往里放东西的真实文件夹。回收站里的条目只能恢复或删除。
    pub(crate) fn folder_entries_are_live(&self) -> bool {
        !matches!(self, Self::Trash)
    }

    pub(crate) fn search(&self) -> Option<&SearchWorkspaceState> {
        match self {
            Self::Search(search) => Some(search),
            Self::Directory(_) | Self::Trash | Self::Network(_) | Self::Administrator(_) => None,
        }
    }

    pub(crate) fn search_mut(&mut self) -> Option<&mut SearchWorkspaceState> {
        match self {
            Self::Search(search) => Some(search),
            Self::Directory(_) | Self::Trash | Self::Network(_) | Self::Administrator(_) => None,
        }
    }
}

impl PartialEq for BrowserLocation {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}

impl Eq for BrowserLocation {}
