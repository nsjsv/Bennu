//! 侧栏的「智能文件夹」和「标签」两组，与主程序同：智能文件夹是主程序存下的搜索写法，标签是搜索服务
//! 索引到的全部标签；点开就是整个索引里的那一次搜索。一个都没有（或服务没运行）时不显示那一组。

use std::time::Duration;

use file_core::Tag;
use file_search::TagFilter;

use super::picker_location::SearchSpec;
use super::{PickerLocation, PickerSession, SessionEffect};

/// 问搜索服务要已知标签最多等这么久：侧栏和它一起出来，服务卡住不能拖着整个侧栏。
const KNOWN_TAGS_WAIT: Duration = Duration::from_millis(300);

impl PickerSession {
    pub(super) fn sidebar_smart_folder_pressed(&mut self, query: String) -> SessionEffect {
        self.begin_navigation(PickerLocation::Search(SearchSpec::SmartFolder(query)))
    }

    pub(super) fn sidebar_tag_pressed(&mut self, tag: &Tag) -> SessionEffect {
        self.begin_navigation(PickerLocation::Search(tag_search(tag)))
    }
}

/// 侧栏一个标签行点开的搜索：名字和颜色都要对上（同名不同色各是一行）。
pub(crate) fn tag_search(tag: &Tag) -> SearchSpec {
    SearchSpec::Tag(TagFilter {
        name: tag.name.as_str().to_owned(),
        color: Some(tag.color),
    })
}

/// 搜索服务索引到的全部标签；服务没运行、没回话时是空的。窗口打开时读一次，不跟着变。
pub(crate) async fn known_tags() -> Vec<Tag> {
    let Ok(socket) = file_search::default_socket_path() else {
        return Vec::new();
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
