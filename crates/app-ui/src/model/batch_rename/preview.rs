use std::cmp::{Ordering, Reverse};
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use file_core::{validate_entry_name, BatchRenameItem};

use super::transforms::{rename_with_rules, PreparedBatchRenameRules};
use super::{
    BatchRenamePreviewStatus, BatchRenameRule, BatchRenameSortMode, BatchRenameSortRule,
    BatchRenameSourceNameError,
};
use crate::model::{DirectoryEntrySnapshot, OperationTargets};

/// 要改名的那些，都在同一个文件夹里，开框时读一次。
#[derive(Debug)]
pub(crate) struct BatchRenameSources {
    folder: PathBuf,
    items: Vec<BatchRenameSource>,
    /// 这个文件夹里没选中的占着的名字。
    taken: HashSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BatchRenameSource {
    pub(crate) name: String,
    pub(crate) modified: Option<SystemTime>,
}

impl BatchRenameSources {
    /// `targets` 都在 `folder` 里，`listing` 是它现在列着的。
    pub(crate) fn read(
        folder: PathBuf,
        targets: &OperationTargets,
        listing: &DirectoryEntrySnapshot,
    ) -> Result<Self, BatchRenameSourceNameError> {
        let items = targets
            .entries()
            .map(|entry| match entry.name().to_str() {
                Some(name) => Ok(BatchRenameSource {
                    name: name.to_owned(),
                    modified: entry.metadata().modified,
                }),
                None => Err(BatchRenameSourceNameError {
                    path: entry.path().to_path_buf(),
                }),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let chosen: HashSet<&str> = items.iter().map(|item| item.name.as_str()).collect();
        let taken = listing
            .iter()
            // 新名字都是 UTF-8 的，撞不上不是 UTF-8 的名字。
            .filter_map(|entry| entry.name().to_str())
            .filter(|name| !chosen.contains(name))
            .map(str::to_owned)
            .collect();
        Ok(Self {
            folder,
            items,
            taken,
        })
    }
}

/// 预览取决于的全部东西。条目是共用的，拷一份很便宜，带去后台算。
#[derive(Debug, Clone)]
pub(crate) struct BatchRenameDraft {
    sources: Arc<BatchRenameSources>,
    /// 选择顺序：选中时的先后，在预览里拖过就是拖成的样子。
    pub(super) order: Arc<[u32]>,
    pub(crate) rules: Vec<BatchRenameRule>,
    pub(crate) sort: BatchRenameSortRule,
    /// 直接改了新名字的几个。
    pub(super) names_by_hand: HashMap<u32, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BatchRenamePreview {
    /// 每个要改名的一行，照编号的顺序。
    pub(super) rows: Vec<BatchRenamePreviewRow>,
    /// 没有一行有问题、至少一行要改。
    pub(super) applicable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct BatchRenamePreviewRow {
    pub(super) item: u32,
    pub(super) target_name: String,
    pub(super) status: BatchRenamePreviewStatus,
}

impl BatchRenameDraft {
    pub(super) fn new(sources: BatchRenameSources) -> Self {
        Self {
            order: (0..sources.items.len() as u32).collect(),
            sources: Arc::new(sources),
            rules: Vec::new(),
            sort: BatchRenameSortRule::default(),
            names_by_hand: HashMap::new(),
        }
    }

    pub(crate) fn count(&self) -> usize {
        self.order.len()
    }

    fn source(&self, item: u32) -> &BatchRenameSource {
        &self.sources.items[item as usize]
    }

    pub(super) fn original_name(&self, item: u32) -> &str {
        &self.source(item).name
    }

    pub(crate) fn preview(&self) -> BatchRenamePreview {
        let prepared = PreparedBatchRenameRules::new(&self.rules);
        let mut rows: Vec<BatchRenamePreviewRow> = self
            .sorted()
            .into_iter()
            .enumerate()
            .map(|(index, item)| {
                let source = self.source(item);
                let renamed = rename_with_rules(&prepared, &self.rules, source, index);
                let status = match renamed {
                    Ok(_) => BatchRenamePreviewStatus::Ready,
                    Err(_) => BatchRenamePreviewStatus::RuleError,
                };
                let by_hand = self.names_by_hand.get(&item).cloned();
                BatchRenamePreviewRow {
                    item,
                    target_name: by_hand
                        .or(renamed.ok())
                        .unwrap_or_else(|| source.name.clone()),
                    status,
                }
            })
            .collect();

        let mut wanted = HashMap::<&str, usize>::with_capacity(rows.len());
        for row in &rows {
            *wanted.entry(&row.target_name).or_default() += 1;
        }
        let statuses: Vec<BatchRenamePreviewStatus> = rows
            .iter()
            .map(|row| {
                let name = row.target_name.as_str();
                if row.status == BatchRenamePreviewStatus::RuleError {
                    BatchRenamePreviewStatus::RuleError
                } else if let Err(reason) = validate_entry_name(OsStr::new(name)) {
                    BatchRenamePreviewStatus::InvalidName(reason)
                } else if wanted[name] > 1 {
                    BatchRenamePreviewStatus::DuplicateTarget
                } else if self.sources.taken.contains(name) {
                    BatchRenamePreviewStatus::ExistingTarget
                } else if self.original_name(row.item) == name {
                    BatchRenamePreviewStatus::Unchanged
                } else {
                    BatchRenamePreviewStatus::Ready
                }
            })
            .collect();
        let mut changed = false;
        let mut in_the_way = false;
        for (row, status) in rows.iter_mut().zip(statuses) {
            row.status = status;
            match status {
                BatchRenamePreviewStatus::Ready => changed = true,
                BatchRenamePreviewStatus::Unchanged => {}
                BatchRenamePreviewStatus::InvalidName(_)
                | BatchRenamePreviewStatus::DuplicateTarget
                | BatchRenamePreviewStatus::ExistingTarget
                | BatchRenamePreviewStatus::RuleError => in_the_way = true,
            }
        }
        BatchRenamePreview {
            applicable: changed && !in_the_way,
            rows,
        }
    }

    pub(super) fn plan(&self, preview: BatchRenamePreview) -> Vec<BatchRenameItem> {
        let folder = &self.sources.folder;
        preview
            .rows
            .into_iter()
            .map(|row| BatchRenameItem {
                from: folder.join(self.original_name(row.item)),
                to: folder.join(row.target_name),
            })
            .collect()
    }

    /// 照选的排法编号的先后。一样的照选择顺序。
    fn sorted(&self) -> Vec<u32> {
        let mut sorted = self.order.to_vec();
        let lower = |item: &u32| self.original_name(*item).to_lowercase();
        let extension = |item: &u32| file_extension_for_sort(self.original_name(*item));
        let modified = |item: &u32| {
            let modified = self.source(*item).modified;
            (modified.is_none(), modified, lower(item))
        };
        match self.sort.mode {
            BatchRenameSortMode::SelectionOrder => {}
            BatchRenameSortMode::NaturalAscending => sorted.sort_by(|left, right| {
                natural_name_cmp(self.original_name(*left), self.original_name(*right))
            }),
            BatchRenameSortMode::NameAscending => sorted.sort_by_cached_key(lower),
            BatchRenameSortMode::NameDescending => {
                sorted.sort_by_cached_key(|item| Reverse(lower(item)));
            }
            BatchRenameSortMode::ModifiedAscending => sorted.sort_by_cached_key(modified),
            BatchRenameSortMode::ModifiedDescending => {
                sorted.sort_by_cached_key(|item| Reverse(modified(item)));
            }
            BatchRenameSortMode::Random => sorted.sort_by_cached_key(|item| {
                *blake3::hash(self.original_name(*item).as_bytes()).as_bytes()
            }),
            BatchRenameSortMode::ExtensionAscending => sorted.sort_by_cached_key(extension),
            BatchRenameSortMode::ExtensionDescending => {
                sorted.sort_by_cached_key(|item| Reverse(extension(item)));
            }
            BatchRenameSortMode::Reverse => sorted.reverse(),
        }
        sorted
    }
}

fn file_extension_for_sort(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("")
        .to_lowercase()
}

fn natural_name_cmp(left: &str, right: &str) -> Ordering {
    let mut left_chars = left.chars().peekable();
    let mut right_chars = right.chars().peekable();

    loop {
        match (left_chars.peek().copied(), right_chars.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(left_char), Some(right_char)) => {
                if left_char.is_ascii_digit() && right_char.is_ascii_digit() {
                    let left_number = consume_ascii_digits(&mut left_chars);
                    let right_number = consume_ascii_digits(&mut right_chars);
                    match compare_ascii_digit_runs(&left_number, &right_number) {
                        Ordering::Equal => continue,
                        ordering => return ordering,
                    }
                }

                let left_lower = left_char.to_ascii_lowercase();
                let right_lower = right_char.to_ascii_lowercase();
                match left_lower.cmp(&right_lower) {
                    Ordering::Equal => {
                        left_chars.next();
                        right_chars.next();
                    }
                    ordering => return ordering,
                }
            }
        }
    }
}

fn consume_ascii_digits(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> String {
    let mut digits = String::new();
    while let Some(character) = chars.peek().copied() {
        if !character.is_ascii_digit() {
            break;
        }
        digits.push(character);
        chars.next();
    }
    digits
}

fn compare_ascii_digit_runs(left: &str, right: &str) -> Ordering {
    let left_trimmed = left.trim_start_matches('0');
    let right_trimmed = right.trim_start_matches('0');
    let left_normalized = if left_trimmed.is_empty() {
        "0"
    } else {
        left_trimmed
    };
    let right_normalized = if right_trimmed.is_empty() {
        "0"
    } else {
        right_trimmed
    };
    match left_normalized.len().cmp(&right_normalized.len()) {
        Ordering::Equal => match left_normalized.cmp(right_normalized) {
            Ordering::Equal => left.len().cmp(&right.len()),
            ordering => ordering,
        },
        ordering => ordering,
    }
}
