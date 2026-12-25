use file_search::mime::NameType;
use std::path::PathBuf;

use crate::error::{SearchError, SearchResult};
use crate::model::SearchFileKind;

use super::content_cooldown::content_cooldown_active;
use super::IndexedEntryStageState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EntryObservationState {
    Observable,
    Inaccessible,
}

impl EntryObservationState {
    pub(super) fn as_storage_value(self) -> &'static str {
        match self {
            Self::Observable => "observable",
            Self::Inaccessible => "inaccessible",
        }
    }

    pub(super) fn from_storage_value(value: &str) -> SearchResult<Self> {
        match value {
            "observable" => Ok(Self::Observable),
            "inaccessible" => Ok(Self::Inaccessible),
            _ => Err(SearchError::InvalidQuery(format!(
                "unsupported entry observation state: {value}"
            ))),
        }
    }
}

/// 已入库文件的持久化签名，用于增量扫描判断是否需要重新索引。
///
/// 不含设备号和 inode：btrfs 子卷、tmpfs 的设备号每次开机重新分配，FAT/exFAT 的 inode
/// 每次挂载重新编号，存下来跨开机比会把没动过的文件全当成改过。文件被换掉、改内容、
/// 改权限时内核都会刷新 ctime，用户态改不回去，所以 ctime 已经认得出换了文件。大小留着：
/// FAT/exFAT 没有真的 ctime（读盘时等于 2 秒精度的 mtime），它是那里唯一的额外保险。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileSignature {
    pub mtime_ns: Option<i64>,
    pub ctime_ns: Option<i64>,
    pub size: u64,
}

impl FileSignature {
    /// mtime 或 ctime 缺失时无法证明内容和访问权限未变，必须重新索引。
    pub(crate) fn matches(self, observed: Self) -> bool {
        self.mtime_ns.is_some() && self.ctime_ns.is_some() && self == observed
    }
}

/// 目录签名，和文件签名一样不含设备号和 inode。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DirectorySignature {
    pub mtime_ns: i64,
    pub ctime_ns: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KnownFileEntry {
    pub path: PathBuf,
    pub state: KnownEntryState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DirectorySnapshot {
    pub path: PathBuf,
    pub parent_path: PathBuf,
    pub root_path: PathBuf,
    pub signature: DirectorySignature,
    pub observation_state: EntryObservationState,
}

/// 已入库的目录：快照，加上它在搜索结果里的那一行在不在、读没读过标签（升级前入库的目录
/// 没有这一行）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KnownDirectory {
    pub snapshot: DirectorySnapshot,
    pub listing_row_current: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KnownDirectChild {
    pub path: PathBuf,
    pub kind: SearchFileKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownEntryState {
    pub signature: FileSignature,
    pub stage_state: IndexedEntryStageState,
    pub(crate) mime_type: Option<String>,
    pub(crate) observation_state: EntryObservationState,
    pub(crate) content_cooldown_until_ms: Option<i64>,
    /// 升级到 schema 16 之前入库的行还没读过标签。
    pub(crate) tags_read: bool,
}

impl KnownEntryState {
    /// 文件没变、类型判断也不会变时可以跳过。名字能定类型时，存的类型要和名字现在给的
    /// 一样（类型库更新后按新规则重做）；类型来自内容时，签名没变内容就没变。
    pub fn allows_signature_skip(&self, observed: FileSignature, name_type: &NameType) -> bool {
        self.observation_state == EntryObservationState::Observable
            && self.content_unchanged(observed, name_type)
            && self.tags_read
            && self.signature.matches(observed)
    }

    /// 内容和类型判断都没变：大小、mtime 都和入库时一样，正文已入库（不是待补），
    /// 名字给的类型也和存的一样。只差 ctime（改了标签或权限）或只差标签没读时，正文不用重读；藏着的行也一样：
    /// 它是所在目录那阵子看不到，自己读不了的文件正文阶段是待补。
    pub(crate) fn content_unchanged(&self, observed: FileSignature, name_type: &NameType) -> bool {
        let type_unchanged = match name_type {
            NameType::Known(mime) => self.mime_type.as_deref() == Some(mime.as_str()),
            NameType::Candidates(_) | NameType::Unknown => true,
        };
        let known = self.signature;
        self.stage_state.allows_signature_skip()
            && type_unchanged
            && known.mtime_ns.is_some()
            && known.mtime_ns == observed.mtime_ns
            && known.size == observed.size
    }

    /// 已入索引的正文还在冷却：这次变化只记元数据，正文到期再补建。
    pub(crate) fn content_is_cooling(&self, now_ms: i64) -> bool {
        self.observation_state == EntryObservationState::Observable
            && self
                .content_cooldown_until_ms
                .is_some_and(|cooldown_until_ms| content_cooldown_active(cooldown_until_ms, now_ms))
    }
}
