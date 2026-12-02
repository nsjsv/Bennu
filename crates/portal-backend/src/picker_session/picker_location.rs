use std::path::{Path, PathBuf};

use file_search::TagFilter;

/// 选择窗口正在看的位置。回收站、搜索结果不是目录、没有路径：需要真实目录的代码只能经
/// [`PickerLocation::directory`] 拿到，它们在类型上拿不到伪路径。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum PickerLocation {
    Directory(PathBuf),
    Trash,
    /// 搜什么是位置的一部分：换了关键词的旧结果对不上，自然丢掉。
    Search(SearchSpec),
}

/// 找的是什么。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum SearchSpec {
    /// 搜索框里打的字，从 `root` 往下找。
    Typed { root: PathBuf, terms: String },
    /// 侧栏的标签：整个索引里带这个标签（名字和颜色都对上）的文件和文件夹，与主程序同。
    Tag(TagFilter),
    /// 侧栏的智能文件夹：主程序存下的写法，整个索引里找。存的是字，每次进来按「现在」重读，
    /// 「今天」跟着日子变。
    SmartFolder(String),
}

impl SearchSpec {
    /// 搜索框里该显示的字：只有打出来的搜索有，侧栏点开的框是空的。
    pub(crate) fn typed_terms(&self) -> Option<&str> {
        match self {
            Self::Typed { terms, .. } => Some(terms),
            Self::Tag(_) | Self::SmartFolder(_) => None,
        }
    }
}

impl PickerLocation {
    pub(crate) fn directory(&self) -> Option<&Path> {
        match self {
            Self::Directory(directory) => Some(directory),
            Self::Trash | Self::Search(_) => None,
        }
    }

    /// 地址栏、面包屑指的文件夹：搜索框里的搜索是搜的那个文件夹；侧栏的标签、智能文件夹找的是
    /// 整个索引，和回收站一样没有。
    pub(crate) fn base_directory(&self) -> Option<&Path> {
        match self {
            Self::Directory(directory) => Some(directory),
            Self::Search(SearchSpec::Typed { root, .. }) => Some(root),
            Self::Search(SearchSpec::Tag(_) | SearchSpec::SmartFolder(_)) | Self::Trash => None,
        }
    }

    pub(crate) fn search(&self) -> Option<&SearchSpec> {
        match self {
            Self::Search(spec) => Some(spec),
            Self::Directory(_) | Self::Trash => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_directory_location_has_a_path() {
        assert_eq!(
            PickerLocation::Directory(PathBuf::from("/srv")).directory(),
            Some(Path::new("/srv"))
        );
        assert_eq!(PickerLocation::Trash.directory(), None);
    }
}
