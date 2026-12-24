//! 压缩包树的展开收起。文件夹预览自己的状态机在 `engine/folder.rs`。

use crate::task::Task;

use crate::preview::{PreviewContent, PreviewState};
use crate::preview_message::PreviewMessage;

impl super::PreviewEngine {
    /// 压缩包里的文件夹（内容一开始就全列出来了，只是收起/展开）。
    pub(crate) fn toggle_archive_tree_directory(&mut self, entry_id: usize) -> Task<PreviewMessage> {
        if let Some(PreviewState::Ready(PreviewContent::Archive { entries, .. })) =
            &mut self.preview
        {
            if let Some(entry) = entries
                .get_mut(entry_id)
                .filter(|entry| entry.is_directory())
            {
                entry.is_expanded = !entry.is_expanded;
            }
        }
        Task::none()
    }
}
