use std::path::Path;

use super::{FileEntryContentModifier, PendingOperation};

/// Bennu 自己放到剪贴板上的那一批（复制或剪切）：粘贴时拿它当操作，界面按它给行挂「已复制」角标、
/// 把「已剪切」的变淡。
///
/// 路径按路径排好：界面每次重建都对每个可见行问一遍「是不是这一批里的」，按选中的顺序线性找是
/// O(可见行 × 批里的数量)。复制 1 万个文件以后滚动、粘贴，主线程四成时间耗在比较路径上（2026-12-09）。
#[derive(Debug, Clone)]
pub(crate) struct ClipboardBatch {
    operation: PendingOperation,
}

impl ClipboardBatch {
    pub(crate) fn new(mut operation: PendingOperation) -> Self {
        let (PendingOperation::Copy(sources) | PendingOperation::Move(sources)) = &mut operation;
        sources.paths.sort();
        Self { operation }
    }

    pub(crate) fn operation(&self) -> &PendingOperation {
        &self.operation
    }

    pub(crate) fn content_modifier_for_path(&self, path: &Path) -> FileEntryContentModifier {
        let (PendingOperation::Copy(sources) | PendingOperation::Move(sources)) = &self.operation;
        if sources
            .paths
            .binary_search_by(|source| source.as_path().cmp(path))
            .is_err()
        {
            return FileEntryContentModifier::None;
        }
        match self.operation {
            PendingOperation::Copy(_) => FileEntryContentModifier::Copied,
            PendingOperation::Move(_) => FileEntryContentModifier::Cut,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use desktop_linux::FileAccess;

    use super::*;
    use crate::model::TransferSources;

    /// 选中的顺序是任意的（倒着框选、按住 Ctrl 跳着点）；批里的每一个都认得出，别的都不算。
    #[test]
    fn every_path_in_the_batch_is_marked_whatever_order_it_was_selected_in() {
        let selected: Vec<PathBuf> = (0..500)
            .rev()
            .map(|index| PathBuf::from(format!("/workspace/item-{index:04}.bin")))
            .collect();
        let batch = ClipboardBatch::new(PendingOperation::Move(TransferSources {
            paths: selected.clone(),
            access: FileAccess::Own,
        }));

        for path in &selected {
            assert_eq!(
                batch.content_modifier_for_path(path),
                FileEntryContentModifier::Cut
            );
        }
        assert_eq!(
            batch.content_modifier_for_path(Path::new("/workspace/item-0500.bin")),
            FileEntryContentModifier::None
        );
        assert_eq!(
            batch.content_modifier_for_path(Path::new("/workspace")),
            FileEntryContentModifier::None
        );
    }
}
