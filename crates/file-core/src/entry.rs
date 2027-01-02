use crate::archive_extraction::ArchiveKind;
use crate::directory_metadata::{DirectoryMetadataRequirement, DirectoryMetadataState};
use crate::entry_record::EntryRecord;
use crate::folder_style::{FolderCover, FolderStyle};
use crate::hidden_names::is_dot_name;
use crate::media::MediaByName;
use crate::mime::TypeName;
use crate::tags::Tag;
use crate::type_family::TypeFamily;
use std::ffi::OsStr;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

/// 条目自己是什么（列目录时就知道，不会变）：链接就是 `Symlink`，不管指向什么。排序、合计、复制删除
/// 看这个；画图标、打开、预览看 [`DirectoryEntry::followed_kind`]。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Directory,
    File,
    Symlink,
    Other,
}

impl FileKind {
    pub fn of(file_type: std::fs::FileType) -> Self {
        if file_type.is_dir() {
            Self::Directory
        } else if file_type.is_file() {
            Self::File
        } else if file_type.is_symlink() {
            Self::Symlink
        } else {
            Self::Other
        }
    }
}

/// 符号链接跟过去看到的东西。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkTarget {
    Directory,
    File,
    /// 设备、管道、套接字。
    Other,
    /// 指向的东西不在了（坏链接）。
    Missing,
}

/// 跟着链接看是什么：链接跟过去是文件夹、文件、其他的就是那个；不是链接、坏链接、还不知道指向什么的
/// 是自己的种类。
pub(crate) fn followed_kind(kind: FileKind, link_target: Option<LinkTarget>) -> FileKind {
    match link_target {
        Some(LinkTarget::Directory) => FileKind::Directory,
        Some(LinkTarget::File) => FileKind::File,
        Some(LinkTarget::Other) => FileKind::Other,
        Some(LinkTarget::Missing) | None => kind,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DirectoryMetadataAvailability {
    Pending,
    #[default]
    Complete,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EntryMetadata {
    pub filesystem_availability: DirectoryMetadataAvailability,
    pub identity_names_availability: DirectoryMetadataAvailability,
    pub len: u64,
    pub modified: Option<SystemTime>,
    pub accessed: Option<SystemTime>,
    pub created: Option<SystemTime>,
    pub changed: Option<SystemTime>,
    pub readonly: bool,
    pub owner_name: Option<String>,
    pub group_name: Option<String>,
    pub permissions_mode: Option<u32>,
    /// 是链接时跟过去看到的东西；不是链接、跟不过去（没权限、绕成圈）、来源不知道（搜索索引）时没有。
    pub link_target: Option<LinkTarget>,
}

impl EntryMetadata {
    pub(crate) fn pending() -> Self {
        Self {
            filesystem_availability: DirectoryMetadataAvailability::Pending,
            identity_names_availability: DirectoryMetadataAvailability::Pending,
            ..Self::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_entry_metadata_leaves_optional_fields_empty() {
        let metadata = EntryMetadata::default();

        assert_eq!(metadata.len, 0);
        assert_eq!(
            metadata.filesystem_availability,
            DirectoryMetadataAvailability::Complete
        );
        assert_eq!(
            metadata.identity_names_availability,
            DirectoryMetadataAvailability::Complete
        );
        assert_eq!(metadata.modified, None);
        assert_eq!(metadata.accessed, None);
        assert_eq!(metadata.created, None);
        assert_eq!(metadata.changed, None);
        assert_eq!(metadata.owner_name, None);
        assert_eq!(metadata.group_name, None);
        assert_eq!(metadata.permissions_mode, None);
        assert_eq!(metadata.link_target, None);
        assert!(!metadata.readonly);
    }

    #[test]
    fn expands_as_directory_covers_directories_and_supported_archives() {
        let entry = |path: &str, kind: FileKind| {
            DirectoryEntry::new(PathBuf::from(path), kind, EntryMetadata::default(), false)
        };

        assert!(entry("/workspace/notes", FileKind::Directory).expands_as_directory());
        assert!(entry("/workspace/bundle.zip", FileKind::File).expands_as_directory());
        assert!(entry("/workspace/photos.tar.gz", FileKind::File).expands_as_directory());
        assert!(!entry("/workspace/notes.txt", FileKind::File).expands_as_directory());
        // 与 entry_acts_as_directory 同口径:按路径扩展名判定,不区分 symlink。
        assert!(entry("/workspace/bundle.zip", FileKind::Symlink).expands_as_directory());
        assert!(!entry("/workspace/link", FileKind::Symlink).expands_as_directory());
    }

    fn file_entry(path: &str) -> DirectoryEntry {
        DirectoryEntry::new(
            PathBuf::from(path),
            FileKind::File,
            EntryMetadata::default(),
            false,
        )
    }

    /// 类别问一次就记在共享记录里，克隆（列表快照）指向同一份；记没记不影响条目相等。
    #[test]
    fn media_by_name_is_inferred_once_and_shared_by_clones() {
        let entry = file_entry("/workspace/photo.png");
        let clone = entry.clone();

        let kind = MediaByName::Image(crate::ImageKind::Raster(crate::RasterSource::Picture));
        assert_eq!(entry.media_by_name(), kind);
        assert!(Arc::ptr_eq(&entry.record, &clone.record));
        assert_eq!(clone.media_by_name(), kind);
        assert_eq!(entry, file_entry("/workspace/photo.png"));
    }

    /// 改名、移动后名字和类别都按新路径来，不沿用旧名字的结论。
    #[test]
    fn relocate_renames_and_infers_again() {
        let mut entry = file_entry("/workspace/notes.txt");
        assert_eq!(entry.media_by_name(), MediaByName::Other);
        assert_eq!(entry.type_family(), TypeFamily::Document);

        entry.relocate(PathBuf::from("/elsewhere/clip.mp4"));

        assert_eq!(entry.path(), Path::new("/elsewhere/clip.mp4"));
        assert_eq!(entry.name(), OsStr::new("clip.mp4"));
        assert_eq!(entry.media_by_name(), MediaByName::Video);
        assert_eq!(entry.type_family(), TypeFamily::Video);
        assert_eq!(entry, file_entry("/elsewhere/clip.mp4"));
    }
}

/// 条目句柄：路径、名字和文件信息都在共享的 [`EntryRecord`] 里（为什么只存一份见那里），
/// 克隆只加引用计数。补上的文件信息写进那一份，这里读到的总是最新的。
#[derive(Clone)]
pub struct DirectoryEntry {
    record: Arc<EntryRecord>,
    /// 在所属目录扫描列表里的位置；不是扫描来的条目（搜索命中等）没有。
    discovery_index: Option<u32>,
}

impl DirectoryEntry {
    /// 链接跟过去看到什么经 `metadata.link_target` 带进来。
    pub fn new(path: PathBuf, kind: FileKind, metadata: EntryMetadata, is_hidden: bool) -> Self {
        let name = path.file_name().unwrap_or(path.as_os_str()).to_os_string();
        Self::from_record(Arc::new(EntryRecord::from_metadata(
            path, name, kind, metadata, is_hidden,
        )))
    }

    pub(crate) fn record(&self) -> &Arc<EntryRecord> {
        &self.record
    }

    pub(crate) fn from_record(record: Arc<EntryRecord>) -> Self {
        Self {
            record,
            discovery_index: None,
        }
    }

    pub fn with_discovery_index(mut self, index: usize) -> Self {
        self.discovery_index =
            Some(u32::try_from(index).expect("a directory has fewer than 2^32 entries"));
        self
    }

    /// 这一刻的它，和以后的比有没有补上什么。
    pub fn sighting(&self) -> EntrySighting {
        let record = &self.record;
        EntrySighting {
            known: [
                record.filesystem_metadata.initialized(),
                record.identity_names.initialized(),
                record.attributes.get().is_some(),
            ],
            entry: self.clone(),
        }
    }

    pub fn discovery_index(&self) -> Option<usize> {
        self.discovery_index.map(|index| index as usize)
    }

    pub fn path(&self) -> &Path {
        self.record.path()
    }

    pub fn name(&self) -> &OsStr {
        self.record.name()
    }

    pub fn kind(&self) -> FileKind {
        self.record.kind
    }

    pub fn is_hidden(&self) -> bool {
        self.record.is_hidden
    }

    pub fn is_broken_symlink(&self) -> bool {
        self.link_target() == Some(LinkTarget::Missing)
    }

    /// 链接跟过去看到的东西；不是链接、文件信息还没补、跟不过去时没有。显示出来的链接在
    /// [`read_entry_attributes`] 那一趟里补上。
    pub fn link_target(&self) -> Option<LinkTarget> {
        self.record.link_target()
    }

    /// 跟着链接看是什么（见 [`FileKind`]）：画图标、出缩略图、打开、展开、预览按它。
    pub fn followed_kind(&self) -> FileKind {
        self.record.followed_kind()
    }

    /// 文件大小，不复制别的信息（排序、汇总每次比较都要读）；还没补或拿不到时是 0。
    pub fn size(&self) -> u64 {
        match self.record.filesystem_metadata() {
            DirectoryMetadataState::Complete(metadata) => metadata.len,
            DirectoryMetadataState::Pending | DirectoryMetadataState::Unavailable(_) => 0,
        }
    }

    /// 这一类信息还没补上（补信息的请求只要这些）。
    pub fn awaits_metadata(&self, requirement: DirectoryMetadataRequirement) -> bool {
        match requirement {
            DirectoryMetadataRequirement::Filesystem => {
                !self.record.filesystem_metadata.initialized()
            }
            DirectoryMetadataRequirement::IdentityNames => {
                !self.record.identity_names.initialized()
            }
        }
    }

    /// 文件大小，还没补上时是 `None`（汇总要知道是不是全都知道了）；拿不到时算 0，和读不了的
    /// 条目一样不计入。
    pub fn size_if_resolved(&self) -> Option<u64> {
        match self.record.filesystem_metadata() {
            DirectoryMetadataState::Complete(metadata) => Some(metadata.len),
            DirectoryMetadataState::Unavailable(_) => Some(0),
            DirectoryMetadataState::Pending => None,
        }
    }

    /// 修改时间，用法同 [`Self::size`]；还没补或拿不到时是 `None`。
    pub fn modified(&self) -> Option<SystemTime> {
        match self.record.filesystem_metadata() {
            DirectoryMetadataState::Complete(metadata) => metadata.modified,
            DirectoryMetadataState::Pending | DirectoryMetadataState::Unavailable(_) => None,
        }
    }

    /// 创建时间，用法同 [`Self::size`]。
    pub fn created(&self) -> Option<SystemTime> {
        match self.record.filesystem_metadata() {
            DirectoryMetadataState::Complete(metadata) => metadata.created,
            DirectoryMetadataState::Pending | DirectoryMetadataState::Unavailable(_) => None,
        }
    }

    /// 访问时间，用法同 [`Self::size`]。
    pub fn accessed(&self) -> Option<SystemTime> {
        match self.record.filesystem_metadata() {
            DirectoryMetadataState::Complete(metadata) => metadata.accessed,
            DirectoryMetadataState::Pending | DirectoryMetadataState::Unavailable(_) => None,
        }
    }

    /// 状态改变时间（ctime），用法同 [`Self::size`]。
    pub fn changed(&self) -> Option<SystemTime> {
        match self.record.filesystem_metadata() {
            DirectoryMetadataState::Complete(metadata) => metadata.changed,
            DirectoryMetadataState::Pending | DirectoryMetadataState::Unavailable(_) => None,
        }
    }

    /// 此刻的文件信息；还在补的部分是 `Pending`。
    pub fn metadata(&self) -> EntryMetadata {
        self.record.metadata()
    }

    /// 换到新路径（改名、移动）：名字和按名字推断的类别跟着换，文件信息照旧。只换自己这个
    /// 句柄，别的列表里指向原记录的不受影响。
    pub fn relocate(&mut self, path: PathBuf) {
        let name = path.file_name().unwrap_or(path.as_os_str()).to_os_string();
        // 名字没变的是上级文件夹搬走了，里面的 `.hidden` 也跟着走。
        let is_hidden = match name == self.name() {
            true => self.is_hidden(),
            false => is_dot_name(&name),
        };
        self.record = Arc::new(self.record.renamed_to(path, name, is_hidden));
    }

    pub fn media_by_name(&self) -> MediaByName {
        self.record.media_by_name()
    }

    pub fn type_family(&self) -> TypeFamily {
        self.record.type_family()
    }

    /// 只看名字的类型，不管它是不是文件夹。
    pub fn type_by_name(&self) -> TypeName {
        self.record.type_by_name()
    }

    /// 名字说是压缩包（或外壳）时是哪种，同 `archive_kind_for_path`。
    pub fn archive_kind(&self) -> Option<ArchiveKind> {
        self.record.archive_kind()
    }

    /// 读到的标签；还没读是 None（见 [`read_entry_attributes`]）。
    pub fn tags(&self) -> Option<&[Tag]> {
        self.record.tags()
    }

    /// 文件夹的样式；还没读是 None（见 [`read_entry_attributes`]），不是文件夹的是默认样式。
    pub fn folder_style(&self) -> Option<&FolderStyle> {
        self.record.folder_style()
    }

    /// 文件夹的封面图：设了、并且读样式时图还在才有。
    pub fn folder_cover(&self) -> Option<&FolderCover> {
        self.record.folder_cover()
    }

    /// 照片墙上宽是高的几倍；还没看过是 None。
    pub fn photo_shape(&self) -> Option<f32> {
        self.record.photo_shape()
    }

    /// 看到了宽是高的几倍，记在条目上，指向它的句柄都看得到。和原来知道的不一样为真。
    pub fn learn_photo_shape(&self, shape: f32) -> bool {
        self.record.learn_photo_shape(shape)
    }

    /// 换上已知的标签（刚写进去的、索引给的）。只换自己这个句柄。
    pub fn with_tags(&self, tags: Vec<Tag>) -> Self {
        Self {
            record: Arc::new(self.record.with_tags(tags)),
            discovery_index: self.discovery_index,
        }
    }

    /// 条目能否在视图中就地展开:真实目录、指向目录的链接,或当文件夹用的压缩包(外壳不算,见
    /// `ArchiveKind`)。列表展开、图标网格 disclosure、视图切换迁移共用这一判定。
    pub fn expands_as_directory(&self) -> bool {
        self.followed_kind() == FileKind::Directory
            || self.archive_kind() == Some(ArchiveKind::Archive)
    }
}

/// 某一刻的条目。条目记录里的信息是后来一样样补上的，同一个句柄前后看到的不一样：要知道从那时起有没有补上什么，拿两次的
/// 比。
#[derive(Clone)]
pub struct EntrySighting {
    entry: DirectoryEntry,
    /// 文件信息、主人和组的名字、标签和文件夹样式，那时各有没有。每样只补一次。
    known: [bool; 3],
}

impl EntrySighting {
    pub fn entry(&self) -> &DirectoryEntry {
        &self.entry
    }
}

/// 同一条记录、补上的还是那几样。不同的记录不比内容。
impl PartialEq for EntrySighting {
    fn eq(&self, other: &Self) -> bool {
        self.known == other.known && Arc::ptr_eq(&self.entry.record, &other.entry.record)
    }
}

/// 按内容比：两个句柄指向不同记录、内容一样也算相等。
impl PartialEq for DirectoryEntry {
    fn eq(&self, other: &Self) -> bool {
        self.discovery_index == other.discovery_index
            && (Arc::ptr_eq(&self.record, &other.record)
                || (self.path() == other.path()
                    && self.name() == other.name()
                    && self.kind() == other.kind()
                    && self.is_hidden() == other.is_hidden()
                    && self.metadata() == other.metadata()
                    && self.tags() == other.tags()))
    }
}

impl Eq for DirectoryEntry {}

impl fmt::Debug for DirectoryEntry {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DirectoryEntry")
            .field("path", &self.path())
            .field("name", &self.name())
            .field("kind", &self.kind())
            .field("metadata", &self.metadata())
            .field("is_hidden", &self.is_hidden())
            .field("discovery_index", &self.discovery_index)
            .finish()
    }
}

/// 给还没读过的条目读扩展属性（标签，文件夹再读样式、找封面图），写进各自的记录（指向同一记录的
/// 句柄都看得到）。阻塞：文件一次 `getxattr`，文件夹两次再加一次 `open`（没设封面时看
/// `.directory`），调用方放到阻塞线程里。只该拿显示出来的条目来读。链接文件信息还没补的先补上（多一次
/// `lstat`、一次 `stat`）：要知道指向什么才画得出图标、才知道读不读文件夹样式；列目录时不碰链接目标。
/// 有一条读到了什么（或补上了链接指向什么）为真：值得重画。
pub fn read_entry_attributes(entries: &[DirectoryEntry]) -> bool {
    let mut found = false;
    for entry in entries {
        found |= entry.record.read_attributes();
    }
    found
}

#[cfg(test)]
#[path = "link_target_tests.rs"]
mod link_target_tests;
