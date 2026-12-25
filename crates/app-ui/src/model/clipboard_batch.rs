use std::path::Path;
use std::sync::{Arc, LazyLock};

use desktop_linux::{FileAccess, FileClipboardOperation, FileClipboardSelection};
use hashbrown::HashTable;

use super::{
    index_by_path, outermost_paths, path_hash, FileEntryContentModifier, OperationTargets,
};

/// Bennu 自己放到剪贴板上的那一批（复制或剪切）：别的程序来要时从它写，粘贴时读不到剪贴板就拿它当操作，界面按它
/// 给行挂「已复制」角标、把「已剪切」的变淡。
///
/// 几万个文件的路径、按路径找的索引要备一阵：放下以后在后台备（[`Self::prepare`]），谁先要谁等它备好。
#[derive(Debug, Clone)]
pub(crate) struct ClipboardBatch(Arc<LazyLock<BatchFiles, PrepareBatch>>);

type PrepareBatch = Box<dyn FnOnce() -> BatchFiles + Send>;

#[derive(Debug)]
struct BatchFiles {
    selection: FileClipboardSelection,
    /// 界面每次重建都对每个可见行问一遍「是不是这一批里的」。
    positions: HashTable<u32>,
}

impl ClipboardBatch {
    pub(crate) fn new(
        operation: FileClipboardOperation,
        targets: OperationTargets,
        access: FileAccess,
    ) -> Self {
        let prepare: PrepareBatch = Box::new(move || {
            let paths = outermost_paths(targets.paths());
            let selection = FileClipboardSelection::new(operation, paths, access);
            BatchFiles {
                positions: index_by_path(&selection.paths, |path| path),
                selection,
            }
        });
        Self(Arc::new(LazyLock::new(prepare)))
    }

    pub(crate) fn prepare(&self) {
        LazyLock::force(&self.0);
    }

    pub(crate) fn selection(&self) -> &FileClipboardSelection {
        &self.0.selection
    }

    /// 还没备好时先不标，备好了会再画一遍。
    pub(crate) fn content_modifier_for_path(&self, path: &Path) -> FileEntryContentModifier {
        let Some(BatchFiles {
            selection,
            positions,
        }) = LazyLock::get(&self.0)
        else {
            return FileEntryContentModifier::None;
        };
        let found = positions.find(path_hash(path), |&position| {
            selection.paths[position as usize] == path
        });
        match (found, selection.operation) {
            (None, _) => FileEntryContentModifier::None,
            (Some(_), FileClipboardOperation::Copy) => FileEntryContentModifier::Copied,
            (Some(_), FileClipboardOperation::Move) => FileEntryContentModifier::Cut,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use file_core::{DirectoryEntry, EntryMetadata, FileKind};

    use super::*;
    use crate::model::DirectoryEntrySnapshot;

    /// 批里的每一个都认得出，别的都不算；没备好时一个都不标。
    #[test]
    fn every_path_in_the_batch_is_marked_and_nothing_else() {
        let paths: Vec<PathBuf> = (0..500)
            .map(|index| PathBuf::from(format!("/workspace/item-{index:04}.bin")))
            .collect();
        let entry = |path: &PathBuf| {
            DirectoryEntry::new(
                path.clone(),
                FileKind::File,
                EntryMetadata::default(),
                false,
            )
        };
        let listing: DirectoryEntrySnapshot = paths.iter().map(entry).collect();
        let mut targets = OperationTargets::default();
        targets.push(&listing, 300..500);
        targets.push(&listing, 0..100);
        let batch = ClipboardBatch::new(FileClipboardOperation::Move, targets, FileAccess::Own);
        assert_eq!(
            batch.content_modifier_for_path(&paths[0]),
            FileEntryContentModifier::None
        );

        batch.prepare();

        for (index, path) in paths.iter().enumerate() {
            let chosen = !(100..300).contains(&index);
            let mark = match chosen {
                true => FileEntryContentModifier::Cut,
                false => FileEntryContentModifier::None,
            };
            assert_eq!(batch.content_modifier_for_path(path), mark, "{path:?}");
        }
        assert_eq!(
            batch.content_modifier_for_path(Path::new("/workspace")),
            FileEntryContentModifier::None
        );
    }
}
