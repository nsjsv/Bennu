//! 一个条目的全部数据只存这一份。扫描得到的列表（[`DiscoveredDirectoryEntry`]）和界面用的列表
//! （[`DirectoryEntry`]）都只放指向它的 `Arc`：原来两边各存一遍路径、名字和文件信息，10 万个文件
//! 的目录平均每条约 640 字节。按需补的文件信息写进这里的一次性格子，持有句柄的地方都能直接读到，
//! 不用再按序号回扫描列表里找最新值。
//!
//! [`DiscoveredDirectoryEntry`]: crate::DiscoveredDirectoryEntry
//! [`DirectoryEntry`]: crate::DirectoryEntry

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::OnceLock;

use tokio::sync::OnceCell;

use crate::archive_extraction::ArchiveKind;
use crate::directory_metadata::{
    metadata_state, read_filesystem_metadata, DirectoryFilesystemMetadata, DirectoryIdentityNames,
    DirectoryMetadataState, DirectoryMetadataUnavailable,
};
use crate::entry::{followed_kind, LinkTarget};
use crate::folder_style::{FolderCover, FolderStyle};
use crate::media::MediaByName;
use crate::mime::TypeName;
use crate::tags::Tag;
use crate::type_family::{name_types, NameTypes, TypeFamily};
use crate::{DirectoryMetadataAvailability, EntryMetadata, FileKind};

/// 文件信息格子：只写一次，`Pending → Complete` 或 `Pending → Unavailable`。补信息是异步的，
/// 同一条目被几个请求同时要时只查一次文件系统，所以用 tokio 的。
pub(crate) type FilesystemCell =
    OnceCell<Result<DirectoryFilesystemMetadata, DirectoryMetadataUnavailable>>;
pub(crate) type IdentityCell =
    OnceCell<Result<DirectoryIdentityNames, DirectoryMetadataUnavailable>>;
/// 扩展属性格子（标签；文件夹另有样式）：空 = 还没读。读到什么都没有不分配（大目录里绝大多数条目
/// 都没有），有就装箱，让格子只占 16 字节——两样放一个格子，每条不多占。读不到（存不了扩展属性的盘、
/// 没权限）按没有记：显示上两者一样，改的时候另读、错误照实报。
pub(crate) type AttributesCell = OnceLock<Option<Box<EntryAttributes>>>;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct EntryAttributes {
    tags: Vec<Tag>,
    /// 只有文件夹有。
    folder_style: FolderStyle,
    /// 读样式时顺带找过（样式里的，再是 `.directory` 里的）：图还在才有。
    folder_cover: Option<FolderCover>,
}

impl EntryAttributes {
    fn boxed(self) -> Option<Box<Self>> {
        (self != Self::default()).then(|| Box::new(self))
    }
}

static DEFAULT_FOLDER_STYLE: FolderStyle = FolderStyle {
    color: None,
    emblem: None,
    icon: None,
};

/// 现成条目（搜索命中、占位条目等）说拿不到信息时没有原因可写。
const UNAVAILABLE_WITHOUT_REASON: &str = "metadata unavailable";

#[derive(Debug)]
pub(crate) struct EntryRecord {
    path: PathBuf,
    /// 显示名和路径最后一段不同时才存（回收站里的条目等）；绝大多数条目省一次分配。
    name: Option<Box<OsStr>>,
    pub(crate) kind: FileKind,
    pub(crate) is_hidden: bool,
    pub(crate) filesystem_metadata: FilesystemCell,
    pub(crate) identity_names: IdentityCell,
    /// 界面每帧都要问可见条目的类别（能不能出缩略图、画哪个图标），按名字查类型库要几微秒：
    /// 第一次问起时算、记在这里。不在列目录时算：大目录里大部分条目从不显示。
    name_types: OnceLock<NameTypes>,
    /// 只给显示出来的条目读（文件名旁的圆点、标签列、文件夹样式），列目录时不读。
    pub(crate) attributes: AttributesCell,
    /// 照片墙上宽是高的几倍（[`SHAPE_UNIT`] 的几倍），0 是还不知道。先照文件头记，缩略图做好了再照它改准，所以不是一次性
    /// 的格子；两个字节正好塞在小字段的空里，每条不多占。
    photo_shape: AtomicU16,
}

/// 长宽比按这么细记：常见的（4:3、3:2、16:9）都正好，最扁能记到五十几倍。
const SHAPE_UNIT: f32 = 1.0 / 1152.0;
/// 两个长宽比差得比这还少（几倍）就算一样：缩略图的边取了整，和原图总差一点。
const SAME_SHAPE: f32 = 0.02;

impl EntryRecord {
    pub(crate) fn new(
        path: PathBuf,
        name: OsString,
        kind: FileKind,
        is_hidden: bool,
        filesystem_metadata: FilesystemCell,
        identity_names: IdentityCell,
    ) -> Self {
        let name = (name.as_os_str() != last_component(&path)).then(|| name.into_boxed_os_str());
        Self {
            path,
            name,
            kind,
            is_hidden,
            filesystem_metadata,
            identity_names,
            name_types: OnceLock::new(),
            attributes: OnceLock::new(),
            photo_shape: AtomicU16::new(0),
        }
    }

    pub(crate) fn photo_shape(&self) -> Option<f32> {
        match self.photo_shape.load(Ordering::Relaxed) {
            0 => None,
            units => Some(f32::from(units) * SHAPE_UNIT),
        }
    }

    /// 知道了长宽比。和原来知道的不一样为真。
    pub(crate) fn learn_photo_shape(&self, shape: f32) -> bool {
        let same = |known: f32| (shape / known - 1.0).abs() < SAME_SHAPE;
        if self.photo_shape().is_some_and(same) {
            return false;
        }
        // 比五十几倍还扁的、还窄的照头记：画的时候早就裁掉两头了。
        let units = (shape / SHAPE_UNIT).round().clamp(1.0, f32::from(u16::MAX));
        self.photo_shape.store(units as u16, Ordering::Relaxed);
        true
    }

    /// 由一份现成的文件信息建条目（搜索命中、占位条目等，不经扫描）：按各部分的状态填格子，
    /// 还没有的留空。链接指向什么只在文件信息齐了时才有意义。
    pub(crate) fn from_metadata(
        path: PathBuf,
        name: OsString,
        kind: FileKind,
        metadata: EntryMetadata,
        is_hidden: bool,
    ) -> Self {
        let filesystem_metadata = match metadata.filesystem_availability {
            DirectoryMetadataAvailability::Pending => OnceCell::new(),
            DirectoryMetadataAvailability::Complete => {
                OnceCell::new_with(Some(Ok(DirectoryFilesystemMetadata {
                    len: metadata.len,
                    modified: metadata.modified,
                    accessed: metadata.accessed,
                    created: metadata.created,
                    changed: metadata.changed,
                    readonly: metadata.readonly,
                    permissions_mode: metadata.permissions_mode,
                    user_id: None,
                    group_id: None,
                    link_target: metadata.link_target,
                })))
            }
            DirectoryMetadataAvailability::Unavailable => OnceCell::new_with(Some(Err(
                DirectoryMetadataUnavailable::new(UNAVAILABLE_WITHOUT_REASON),
            ))),
        };
        let identity_names = match metadata.identity_names_availability {
            DirectoryMetadataAvailability::Pending => OnceCell::new(),
            DirectoryMetadataAvailability::Complete => {
                OnceCell::new_with(Some(Ok(DirectoryIdentityNames {
                    owner_name: metadata.owner_name,
                    group_name: metadata.group_name,
                })))
            }
            DirectoryMetadataAvailability::Unavailable => OnceCell::new_with(Some(Err(
                DirectoryMetadataUnavailable::new(UNAVAILABLE_WITHOUT_REASON),
            ))),
        };
        Self::new(
            path,
            name,
            kind,
            is_hidden,
            filesystem_metadata,
            identity_names,
        )
    }

    /// 换到新路径（改名、移动）：文件信息和标签不变（扩展属性跟着文件走），已补的照用；
    /// 类别按新名字重新推断。
    pub(crate) fn renamed_to(&self, path: PathBuf, name: OsString, is_hidden: bool) -> Self {
        let mut renamed = Self::new(
            path,
            name,
            self.kind,
            is_hidden,
            self.filesystem_metadata.clone(),
            self.identity_names.clone(),
        );
        renamed.attributes = self.attributes.clone();
        renamed.photo_shape = AtomicU16::new(self.photo_shape.load(Ordering::Relaxed));
        renamed
    }

    /// 同一个条目换上已知的标签（刚写进去的、索引给的）。还没读过的文件夹样式不知道，就整个留着不读：
    /// 显示时连标签一起再读一次，不能把样式当成没有。没读过的链接可能指向文件夹，一样留着。
    pub(crate) fn with_tags(&self, tags: Vec<Tag>) -> Self {
        let name = self.name().to_os_string();
        let mut tagged = self.renamed_to(self.path.clone(), name, self.is_hidden);
        let mut attributes = match self.attributes.get() {
            Some(attributes) => attributes.as_deref().cloned().unwrap_or_default(),
            None if matches!(self.kind, FileKind::Directory | FileKind::Symlink) => return tagged,
            None => EntryAttributes::default(),
        };
        attributes.tags = tags;
        tagged.attributes = OnceLock::from(attributes.boxed());
        tagged
    }

    pub(crate) fn tags(&self) -> Option<&[Tag]> {
        self.attributes.get().map(|attributes| {
            attributes
                .as_deref()
                .map_or(&[][..], |attributes| attributes.tags.as_slice())
        })
    }

    /// 文件夹的样式；还没读是 `None`，不是文件夹的是默认样式。
    pub(crate) fn folder_style(&self) -> Option<&FolderStyle> {
        self.attributes.get().map(|attributes| {
            attributes
                .as_deref()
                .map_or(&DEFAULT_FOLDER_STYLE, |attributes| &attributes.folder_style)
        })
    }

    /// 封面图还在时它的路径和版本（缩略图按大小、修改时间认版本）；还没读、没设、图不在了都是 `None`。
    pub(crate) fn folder_cover(&self) -> Option<&FolderCover> {
        self.attributes.get()?.as_deref()?.folder_cover.as_ref()
    }

    /// 没读过就读一次（文件读标签，文件夹和指向文件夹的链接再读样式、找封面图）；别的线程正读着就等它。
    /// 阻塞。链接的文件信息还没补就先补上（见 [`crate::read_entry_attributes`]）。读到了什么（标签、样式、
    /// 封面）或补上了链接指向什么为真：大多数条目什么都没有，读完界面不用重画。
    pub(crate) fn read_attributes(&self) -> bool {
        // 读失败不写：留给补信息的请求去读、去报警告。
        let read_now = (self.kind == FileKind::Symlink && !self.filesystem_metadata.initialized())
            .then(|| read_filesystem_metadata(&self.path).ok())
            .flatten();
        let link_target = read_now
            .as_ref()
            .map_or_else(|| self.link_target(), |metadata| metadata.link_target);
        let is_folder = followed_kind(self.kind, link_target) == FileKind::Directory;
        // 别的请求同时在补时写不进去，用它的；这次读到的照样拿来定读不读文件夹样式。
        let link_followed =
            read_now.is_some_and(|metadata| self.filesystem_metadata.set(Ok(metadata)).is_ok());
        let found = self
            .attributes
            .get_or_init(|| {
                let (folder_style, folder_cover) = if is_folder {
                    let style =
                        crate::folder_style::read_folder_style(&self.path).unwrap_or_default();
                    let cover = FolderCover::find(&self.path, &style);
                    (style, cover)
                } else {
                    (FolderStyle::default(), None)
                };
                EntryAttributes {
                    tags: crate::tags::read_tags(&self.path).unwrap_or_default(),
                    folder_style,
                    folder_cover,
                }
                .boxed()
            })
            .is_some();
        link_followed || found
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn name(&self) -> &OsStr {
        self.name
            .as_deref()
            .unwrap_or_else(|| last_component(&self.path))
    }

    pub(crate) fn filesystem_metadata(
        &self,
    ) -> DirectoryMetadataState<'_, DirectoryFilesystemMetadata> {
        metadata_state(&self.filesystem_metadata)
    }

    pub(crate) fn identity_names(&self) -> DirectoryMetadataState<'_, DirectoryIdentityNames> {
        metadata_state(&self.identity_names)
    }

    pub(crate) fn media_by_name(&self) -> MediaByName {
        self.name_types().media
    }

    pub(crate) fn type_family(&self) -> TypeFamily {
        self.name_types().family
    }

    pub(crate) fn type_by_name(&self) -> TypeName {
        self.name_types().name
    }

    pub(crate) fn archive_kind(&self) -> Option<ArchiveKind> {
        self.name_types().archive
    }

    fn name_types(&self) -> NameTypes {
        *self.name_types.get_or_init(|| name_types(&self.path))
    }

    pub(crate) fn link_target(&self) -> Option<LinkTarget> {
        match self.filesystem_metadata() {
            DirectoryMetadataState::Complete(metadata) => metadata.link_target,
            DirectoryMetadataState::Pending | DirectoryMetadataState::Unavailable(_) => None,
        }
    }

    pub(crate) fn followed_kind(&self) -> FileKind {
        followed_kind(self.kind, self.link_target())
    }

    /// 此刻的文件信息：还没补的部分标成 `Pending`，拿不到的标成 `Unavailable`。
    pub(crate) fn metadata(&self) -> EntryMetadata {
        let mut metadata = EntryMetadata::pending();
        match self.filesystem_metadata() {
            DirectoryMetadataState::Pending => {}
            DirectoryMetadataState::Complete(filesystem) => {
                metadata.filesystem_availability = DirectoryMetadataAvailability::Complete;
                metadata.len = filesystem.len;
                metadata.modified = filesystem.modified;
                metadata.accessed = filesystem.accessed;
                metadata.created = filesystem.created;
                metadata.changed = filesystem.changed;
                metadata.readonly = filesystem.readonly;
                metadata.permissions_mode = filesystem.permissions_mode;
                metadata.link_target = filesystem.link_target;
            }
            DirectoryMetadataState::Unavailable(_) => {
                metadata.filesystem_availability = DirectoryMetadataAvailability::Unavailable;
            }
        }
        match self.identity_names() {
            DirectoryMetadataState::Pending => {}
            DirectoryMetadataState::Complete(identity_names) => {
                metadata.identity_names_availability = DirectoryMetadataAvailability::Complete;
                metadata.owner_name = identity_names.owner_name.clone();
                metadata.group_name = identity_names.group_name.clone();
            }
            DirectoryMetadataState::Unavailable(_) => {
                metadata.identity_names_availability = DirectoryMetadataAvailability::Unavailable;
            }
        }
        metadata
    }
}

/// 没有最后一段的路径（`/`）拿整个路径当名字。
fn last_component(path: &Path) -> &OsStr {
    path.file_name().unwrap_or(path.as_os_str())
}
