//! 做完一件事，东西从眼前没了（进了回收站、挪去了没开着的文件夹）：窗口底下浮出一句它去了哪，旁边就能撤。手滑拖错、
//! 删错的当场就看得出来，不用先去找它。东西还看得见的（粘贴到这里、改名）不说。

use std::path::Path;

use bennu_theme::measured_text::format_middle_ellipsized_text;
use file_operations::CompletedTransfer;

use super::FileBrowser;
use crate::operation_history::FileOperationHistoryItem;

/// 名字最多写几个字，再长省略中间。
const NAME_MAX_CHARS: usize = 36;

pub(super) struct UndoOffer {
    sentence: String,
    /// 说的是撤销历史动到第几次时最上面那条。
    revision: u64,
}

impl FileBrowser {
    /// 历史刚记了一条：东西看不见了就说去了哪。
    pub(super) fn offer_undo(&mut self) {
        let (items, revision) = self.operation_history.latest();
        let sentence = match items.first().expect("刚记的一条至少有一项") {
            FileOperationHistoryItem::Trash { restore_entries } => match restore_entries.as_slice()
            {
                [entry] => tr!("“%1” moved to Trash", short_name(&entry.original_path)),
                entries => tr!("%1 items moved to Trash", entries.len()),
            },
            FileOperationHistoryItem::Move { transfers } => match self.left_sight(transfers) {
                Some(sentence) => sentence,
                None => return,
            },
            FileOperationHistoryItem::Rename { .. }
            | FileOperationHistoryItem::BatchRename { .. }
            | FileOperationHistoryItem::CreateDirectory { .. }
            | FileOperationHistoryItem::CreateDirectories { .. }
            | FileOperationHistoryItem::MadeMissingDirectories { .. }
            | FileOperationHistoryItem::CreateEmptyFile { .. }
            | FileOperationHistoryItem::Appeared { .. }
            | FileOperationHistoryItem::Copy { .. }
            | FileOperationHistoryItem::LeftBehind { .. }
            | FileOperationHistoryItem::GatheredIntoNewFolder { .. }
            | FileOperationHistoryItem::ChangeTags { .. } => return,
        };
        self.undo_offer = Some(UndoOffer { sentence, revision });
    }

    /// 挪去的文件夹现在没有哪个窗格开着：说挪去了哪。
    fn left_sight(&self, transfers: &[CompletedTransfer]) -> Option<String> {
        let first = transfers.first()?;
        let folder = first.target.parent()?;
        if self.displayed_directories().any(|shown| shown == folder) {
            return None;
        }
        Some(match transfers {
            [moved] => tr!(
                "“%1” moved to “%2”",
                short_name(&moved.source),
                short_name(folder)
            ),
            moved => tr!("%1 items moved to “%2”", moved.len(), short_name(folder)),
        })
    }

    /// 现在该说的那句，和它是第几次的。之后又做了别的、已经撤了，就不再说：再按撤的是另一件事。
    pub(crate) fn undo_offer(&self) -> Option<(&str, u64)> {
        let offer = self.undo_offer.as_ref()?;
        let (_, revision) = self.operation_history.latest();
        (offer.revision == revision).then_some((&offer.sentence, revision))
    }

    pub(super) fn withdraw_undo_offer(&mut self, revision: u64) {
        self.undo_offer.take_if(|offer| offer.revision == revision);
    }
}

fn short_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    format_middle_ellipsized_text(&name.to_string_lossy(), NAME_MAX_CHARS)
}

#[cfg(test)]
#[path = "undo_offer_tests.rs"]
mod tests;
