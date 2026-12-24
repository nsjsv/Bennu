//! 文件区里条目怎么标：还没粘贴的剪切、复制，被 `.gitignore` 忽略的。

use std::path::Path;

use super::FileBrowser;
use crate::model::FileEntryContentModifier;

impl FileBrowser {
    /// 剪切、复制的标记优先；其次是被 `.gitignore` 忽略的变淡。
    pub(crate) fn file_entry_content_modifier(&self, path: &Path) -> FileEntryContentModifier {
        let pending = self
            .clipboard_batch
            .as_ref()
            .map_or(FileEntryContentModifier::None, |batch| {
                batch.content_modifier_for_path(path)
            });
        if pending == FileEntryContentModifier::None && self.git_ignores(path) {
            return FileEntryContentModifier::GitIgnored;
        }
        pending
    }
}
