//! 侧栏的「智能文件夹」和「标签」两组，与主程序同：智能文件夹是主程序存下的搜索写法，标签是主程序的清单加上搜索服务
//! 索引到的，按名字分层排成树（`bennu_sidebar::SidebarTagTree`）；点开就是整个索引里的那一次搜索，点上层连下层一起找。
//! 一个都没有时不显示那一组。

use std::time::Duration;

use bennu_sidebar::TagTreeRow;
use file_search::{KnownTags, TagFilter};

use super::picker_location::SearchSpec;
use super::{PickerLocation, PickerSession, SessionEffect};

/// 问搜索服务要已知标签最多等这么久：侧栏和它一起出来，服务卡住不能拖着整个侧栏。
const KNOWN_TAGS_WAIT: Duration = Duration::from_millis(300);

impl PickerSession {
    pub(super) fn sidebar_smart_folder_pressed(&mut self, query: String) -> SessionEffect {
        self.begin_navigation(PickerLocation::Search(SearchSpec::SmartFolder(query)))
    }

    pub(super) fn sidebar_tag_pressed(&mut self, filter: TagFilter) -> SessionEffect {
        self.begin_navigation(PickerLocation::Search(SearchSpec::Tag(filter)))
    }

    pub(super) fn sidebar_tag_fold_toggled(&mut self, key: String) -> SessionEffect {
        self.sidebar.tag_tree.toggle_fold(key);
        self.sidebar.relist_tags();
        SessionEffect::None
    }

    pub(super) fn sidebar_all_tags_toggled(&mut self) -> SessionEffect {
        self.sidebar.tag_tree.toggle_all();
        SessionEffect::None
    }
}

/// 侧栏一个标签行点开找什么：这一支，哪种颜色都算（同名不同色合成一行，这里没有颜色排）。
pub(crate) fn tag_row_filter(row: &TagTreeRow) -> TagFilter {
    TagFilter {
        name: row.scope.clone(),
        color: None,
    }
}

/// 搜索服务索引到的标签；服务没运行、没回话时是空的。窗口打开时读一次，不跟着变。
pub(crate) async fn known_tags() -> KnownTags {
    let Ok(socket) = file_search::default_socket_path() else {
        return KnownTags::default();
    };
    let read = async {
        let mut watch = file_search::KnownTagsWatch::connect(&socket).await.ok()?;
        watch.next().await.ok()
    };
    tokio::time::timeout(KNOWN_TAGS_WAIT, read)
        .await
        .ok()
        .flatten()
        .unwrap_or_default()
}
