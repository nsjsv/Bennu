//! 属性窗口：一页从上到下看完。加载中、读不了、单选、多选都是同一个架子，打开时布局不跳。
//!
//! 主窗口那边把 [`FilePropertiesState`] 写成要显示的几组行（[`PropertiesSnapshot`]），字都在那边按界面语言排好；
//! 这边只按行画，点了送 [`FilePropertiesMessage`] 回去。

#[cfg(test)]
mod tests;
mod view;

use std::ffi::OsStr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

use bennu_preview::entry_icons::{path_entry_icon, EntryIcon};
use bennu_preview::formatting::file_kind_label;
use bennu_preview::info_overlay::InfoRow;
use bennu_preview::system_icon::SystemIcon;
use bennu_theme::file_icons::{FileIcon, FileIconStyle};
use bennu_theme::icons::IconSymbol;
use bennu_ui_types::image::Handle;
use file_core::{ChosenIcon, FileKind, FolderEmblem, FolderStyle, Tag, TagColor, VolumeUsage};

use super::page::Note;
use crate::app::FileBrowser;
use crate::formatting::{format_file_size, format_system_time, item_count_label};
use crate::model::{
    FilePropertiesAggregateSnapshot, FilePropertiesDirectoryContents,
    FilePropertiesDirectoryContentsState, FilePropertiesKindDetails, FilePropertiesLoadState,
    FilePropertiesLookup, FilePropertiesOwner, FilePropertiesPermissionClass,
    FilePropertiesPermissionUpdate, FilePropertiesPresentation, FilePropertiesSnapshot,
    FilePropertiesState, PermissionSpread,
};
use crate::view::property_text::{
    display_path, display_permissions, display_size, time_rows, type_text,
};

/// 开多大、最小多大（放大前的逻辑像素）。
pub(super) const DEFAULT_SIZE: (u32, u32) = (480, 660);
pub(super) const MIN_SIZE: (u32, u32) = (420, 440);

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PropertiesSnapshot {
    /// 刷新按得了没有：权限还在写时按不了，免得读回来的和正在写的打架。
    refreshable: bool,
    /// 顶上的大图标、名字、一行灰字；还没读完、读不了时没有。
    heading: Option<Heading>,
    groups: Vec<Group>,
}

#[derive(Clone, Debug, PartialEq)]
struct Heading {
    icon: EntryIcon,
    /// 主窗口手上有它的缩略图时画缩略图。
    thumbnail: Option<Handle>,
    /// 文件夹设的样式：改了当场看得到。
    style: Option<FolderStyle>,
    title: String,
    subtitle: String,
}

#[derive(Clone, Debug, PartialEq)]
struct Group {
    title: Option<String>,
    rows: Vec<Row>,
}

impl Group {
    fn untitled(rows: Vec<Row>) -> Self {
        Self { title: None, rows }
    }

    fn titled(title: String, rows: Vec<Row>) -> Self {
        Self {
            title: Some(title),
            rows,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Row {
    /// 左边名字，右边值（能选、能复制）。`counting` 是文件夹里面还在数：值后面转一个小圈。
    Value {
        label: String,
        value: String,
        counting: bool,
    },
    /// 磁盘用量：值下面一条已用的比例。
    Meter {
        label: String,
        value: String,
        used: f32,
    },
    /// 只有一句话（在读、读不了、在存权限）。
    Notice(Note),
    /// 名字下面一行说明，右边没有控件。
    Label {
        title: String,
        note: Option<Note>,
    },
    /// 有哪些标签；`editor` 是点「编辑…」时在主窗口里编辑谁的标签，存不了标签的盘上没有。
    Tags {
        tags: Result<Vec<Tag>, String>,
        editor: Option<Arc<[PathBuf]>>,
    },
    /// 所有者、用户组、其他人里的一行：读、写、执行三个开关，点一下立即保存。
    Permission {
        class: FilePropertiesPermissionClass,
        note: String,
        permissions: PermissionSpread,
        editable: bool,
    },
    /// 文件夹的「应用到里面的所有项目」。
    ApplyToEnclosed {
        enabled: bool,
    },
    /// 文件夹样式的颜色：`current` 是单个文件夹时它现在的（几个文件夹没有「当前」）。
    FolderColor {
        current: Option<Option<TagColor>>,
        editable: bool,
    },
    FolderEmblem {
        current: Option<Option<FolderEmblem>>,
        editable: bool,
    },
    /// 图标：现在用的叫什么；`removable` 是有选过的可去掉。
    FolderIcon {
        note: Option<String>,
        editable: bool,
        removable: bool,
    },
    FolderReset {
        enabled: bool,
    },
}

impl PropertiesSnapshot {
    /// 属性窗口开着（有属性状态）时那一份。
    pub(crate) fn of(browser: &FileBrowser) -> Option<Self> {
        let properties = browser.properties.as_ref()?;
        let mut snapshot = Self::from_state(properties, browser.user_config().file_icon_style);
        if let (Some(heading), Some(path)) =
            (&mut snapshot.heading, properties.targets.single_path())
        {
            let ready = browser.thumbnail_cache.smallest_ready_for_source(path);
            heading.thumbnail = ready.map(|ready| ready.handle.clone());
        }
        Some(snapshot)
    }

    fn from_state(properties: &FilePropertiesState, icons: FileIconStyle) -> Self {
        let update = &properties.permission_update;
        let mut snapshot = Self {
            refreshable: !update.is_in_progress(),
            heading: None,
            groups: Vec::new(),
        };
        let failure = properties.folder_style_failure.as_deref();
        match &properties.load_state {
            FilePropertiesLoadState::Loading => {
                snapshot.groups.push(Group::untitled(vec![Row::Label {
                    title: tr!("Loading properties..."),
                    note: Some(Note::Hint(target_label(properties))),
                }]));
            }
            FilePropertiesLoadState::Failed(error) => {
                snapshot.groups.push(Group::untitled(vec![
                    Row::Label {
                        title: tr!("Could not load properties"),
                        note: Some(Note::Hint(target_label(properties))),
                    },
                    Row::Notice(Note::Error(error.clone())),
                ]));
            }
            FilePropertiesLoadState::LoadingAggregate(aggregate) => {
                snapshot.aggregate(aggregate, icons, true);
            }
            FilePropertiesLoadState::Loaded(FilePropertiesPresentation::Aggregate(aggregate)) => {
                snapshot.aggregate(aggregate, icons, false);
                // 选中的里有文件夹：一起改样式（文件不受影响），没有「当前」可高亮。
                if aggregate.directory_count > 0 {
                    snapshot
                        .groups
                        .push(folder_style_group(None, None, failure));
                }
                snapshot.permissions(update, aggregate.permissions, None, false);
            }
            FilePropertiesLoadState::Loaded(FilePropertiesPresentation::Single(single)) => {
                snapshot.single(properties, single, icons);
            }
        }
        snapshot
    }

    /// 标题；基本信息；标签；样式（文件夹）；详细信息（图片、音视频）；磁盘；时间；权限。
    fn single(
        &mut self,
        properties: &FilePropertiesState,
        single: &FilePropertiesSnapshot,
        icons: FileIconStyle,
    ) {
        let kind = single.details.kind();
        self.heading = Some(Heading {
            icon: path_entry_icon(icons, kind, &single.location.join(&single.name)),
            thumbnail: None,
            style: single.folder_style.as_ref().ok().cloned(),
            title: display_name(&single.name),
            subtitle: heading_subtitle(single),
        });
        self.groups.push(Group::untitled(basic_rows(single)));
        self.groups
            .push(Group::untitled(vec![tags_row(properties, single)]));
        if kind == FileKind::Directory {
            self.groups.push(folder_style_group(
                single.folder_style.as_ref().ok(),
                single
                    .folder_style
                    .as_ref()
                    .err()
                    .map(crate::app::folder_style_error_text),
                properties.folder_style_failure.as_deref(),
            ));
        }
        if let FilePropertiesKindDetails::File(file) = &single.details {
            self.groups
                .extend(file.media_details.as_ref().and_then(media_details_group));
        }
        self.groups.push(volume_group(&single.volume));
        self.groups.push(Group::untitled(
            time_rows(single)
                .into_iter()
                .map(|(label, value)| value_row(label, value))
                .collect(),
        ));
        self.permissions(
            &properties.permission_update,
            single.permissions.map(PermissionSpread::of),
            Some(&single.owner),
            kind == FileKind::Directory,
        );
    }

    /// 多选：标题是「N 项」，下面是各类各几个、在哪、总大小，时间只在大家都一样时有。`counting` 是还在数。
    fn aggregate(
        &mut self,
        aggregate: &FilePropertiesAggregateSnapshot,
        icons: FileIconStyle,
        counting: bool,
    ) {
        let total = |label: String, value: String| Row::Value {
            label,
            value,
            counting,
        };
        self.heading = Some(Heading {
            icon: match icons {
                FileIconStyle::Colored => EntryIcon::Colored(FileIcon::FILE),
                FileIconStyle::Monochrome => EntryIcon::Monochrome(IconSymbol::File),
                FileIconStyle::System => EntryIcon::System {
                    icon: SystemIcon::UNKNOWN,
                    instead: FileIcon::FILE,
                },
            },
            thumbnail: None,
            style: None,
            title: item_count_label(aggregate.target_count),
            subtitle: aggregate_type_label(aggregate),
        });
        let location = aggregate
            .common_parent
            .as_deref()
            .map(display_path)
            .unwrap_or_else(|| tr!("Multiple locations"));
        let counts = tr!(
            "%1 files, %2 folders, %3 links, %4 other",
            aggregate.file_count,
            aggregate.directory_count,
            aggregate.symlink_count,
            aggregate.other_count
        );
        self.groups.push(Group::untitled(vec![
            value_row(tr!("Types"), counts),
            value_row(tr!("Location"), location),
            total(tr!("Size"), display_size(aggregate.total_size_bytes)),
            total(
                tr!("Size on disk"),
                display_size(aggregate.total_disk_size_bytes),
            ),
            total(
                tr!("Contents"),
                display_contents(&aggregate.recursive_contents),
            ),
        ]));
        let common_time = |label: String, time: Option<SystemTime>| {
            value_row(
                label,
                time.map(format_system_time)
                    .unwrap_or_else(|| tr!("Mixed or unavailable")),
            )
        };
        self.groups.push(Group::untitled(vec![
            common_time(tr!("Created"), aggregate.common_created),
            common_time(tr!("Modified"), aggregate.common_modified),
            common_time(tr!("Accessed"), aggregate.common_accessed),
            common_time(tr!("Status Changed"), aggregate.common_changed),
        ]));
    }

    /// 权限：所有者、用户组、其他人三行，最后一行是现在的模式；文件夹多一行「应用到里面的所有项目」。改不了的
    /// 说明只能看。在存、存完有没有失败的写在最后。
    fn permissions(
        &mut self,
        update: &FilePropertiesPermissionUpdate,
        permissions: Option<PermissionSpread>,
        owner: Option<&FilePropertiesOwner>,
        is_directory: bool,
    ) {
        let editable = !update.is_in_progress();
        let rows = match update.pending_permissions().or(permissions) {
            Some(permissions) => {
                let mut rows: Vec<Row> = FilePropertiesPermissionClass::ALL
                    .into_iter()
                    .map(|class| Row::Permission {
                        class,
                        note: permission_subject_note(class, owner),
                        permissions,
                        editable,
                    })
                    .collect();
                rows.push(value_row(
                    tr!("Current mode"),
                    match permissions.uniform() {
                        Some(permissions) => display_permissions(permissions),
                        None => tr!("Not all the same; an outlined one is on for some"),
                    },
                ));
                if is_directory {
                    rows.push(Row::ApplyToEnclosed { enabled: editable });
                }
                rows
            }
            None => vec![Row::Label {
                title: tr!("Permissions are read-only"),
                note: Some(Note::Hint(tr!(
                    "Permission editing is unavailable for this item."
                ))),
            }],
        };
        let mut group = Group::titled(tr!("Permissions"), rows);
        group
            .rows
            .extend(permissions_status(update).map(Row::Notice));
        self.groups.push(group);
    }
}

fn value_row(label: String, value: String) -> Row {
    Row::Value {
        label,
        value,
        counting: false,
    }
}

fn target_label(properties: &FilePropertiesState) -> String {
    match properties.targets.single_path() {
        Some(path) => display_path(path),
        None => item_count_label(properties.targets.paths().len()),
    }
}

/// 「标签」：有哪些，旁边「编辑…」在主窗口里打开「标签…」浮窗。存不了标签的盘上说明原因、按钮不能点。
fn tags_row(properties: &FilePropertiesState, single: &FilePropertiesSnapshot) -> Row {
    let tags = single.tags.as_ref();
    Row::Tags {
        tags: tags
            .cloned()
            .map_err(file_operations::tag_access_error_text),
        editor: single
            .tags
            .is_ok()
            .then(|| Arc::clone(properties.targets.paths())),
    }
}

/// 普通文件「PNG 图像 · 2.1 MB」，其余是种类名。
fn heading_subtitle(single: &FilePropertiesSnapshot) -> String {
    match &single.details {
        FilePropertiesKindDetails::File(file) => format!(
            "{} · {}",
            file.description
                .clone()
                .unwrap_or_else(|| file_kind_label(FileKind::File)),
            format_file_size(single.size_bytes)
        ),
        details => file_kind_label(details.kind()),
    }
}

fn basic_rows(single: &FilePropertiesSnapshot) -> Vec<Row> {
    // 重量（Refreshing）时摆着的是上次数完的数，不转圈：小文件夹重量一眨眼就完，转圈会一闪一闪。
    let counting = matches!(
        single.details,
        FilePropertiesKindDetails::Directory(FilePropertiesDirectoryContentsState::Loading(_))
    );
    let total = |label: String, value: String| Row::Value {
        label,
        value,
        counting,
    };
    let mut rows = vec![
        value_row(tr!("Type"), type_text(&single.details)),
        total(tr!("Size"), display_size(single.size_bytes)),
        total(tr!("Size on disk"), display_size(single.disk_size_bytes)),
    ];
    if let FilePropertiesKindDetails::Directory(contents) = &single.details {
        rows.push(total(tr!("Contents"), contents_text(contents)));
    }
    rows.push(value_row(tr!("Location"), display_path(&single.location)));
    match &single.details {
        FilePropertiesKindDetails::Symlink(target) => rows.push(value_row(
            tr!("Points to"),
            match target {
                Ok(target) => display_path(target),
                Err(error) => tr!("Unavailable (%1)", error),
            },
        )),
        FilePropertiesKindDetails::File(file) => rows.push(value_row(
            tr!("Open with"),
            default_application_text(&file.default_application),
        )),
        FilePropertiesKindDetails::Directory(_) | FilePropertiesKindDetails::Other => {}
    }
    rows
}

fn contents_text(contents: &FilePropertiesDirectoryContentsState) -> String {
    match contents {
        FilePropertiesDirectoryContentsState::Loading(contents) => contents
            .as_ref()
            .map(display_contents)
            .unwrap_or_else(|| tr!("Calculating...")),
        FilePropertiesDirectoryContentsState::Loaded(contents)
        | FilePropertiesDirectoryContentsState::Refreshing(contents) => display_contents(contents),
        FilePropertiesDirectoryContentsState::Failed(error) => tr!("Unavailable (%1)", error),
    }
}

fn default_application_text(application: &FilePropertiesLookup<Option<String>>) -> String {
    match application {
        FilePropertiesLookup::Pending => tr!("Reading..."),
        FilePropertiesLookup::Ready(Some(name)) => name.clone(),
        FilePropertiesLookup::Ready(None) => tr!("No default application"),
        FilePropertiesLookup::Failed(error) => tr!("Unavailable (%1)", error),
    }
}

/// 读完是空的（名字像视频、内容不是的 `.ts`）就没有这一组。
fn media_details_group(details: &FilePropertiesLookup<Vec<InfoRow>>) -> Option<Group> {
    let rows = match details {
        FilePropertiesLookup::Pending => vec![Row::Notice(Note::Hint(tr!("Reading...")))],
        FilePropertiesLookup::Ready(rows) if rows.is_empty() => return None,
        FilePropertiesLookup::Ready(rows) => rows
            .iter()
            .map(|row| value_row(row.label.clone(), row.value.clone()))
            .collect(),
        FilePropertiesLookup::Failed(error) => vec![Row::Notice(Note::Error(error.clone()))],
    };
    Some(Group::titled(tr!("Details"), rows))
}

/// 挂载点和文件系统；用量条是已用的比例，字写还能用多少。
fn volume_group(volume: &Result<VolumeUsage, String>) -> Group {
    let rows = match volume {
        Ok(volume) => vec![
            value_row(
                tr!("Mounted on"),
                format!("{} · {}", display_path(&volume.mount_point), volume.fs_type),
            ),
            Row::Meter {
                label: tr!("Free space"),
                value: tr!(
                    "%1 free of %2",
                    format_file_size(volume.available_bytes),
                    format_file_size(volume.total_bytes)
                ),
                used: used_fraction(volume),
            },
        ],
        Err(error) => vec![Row::Notice(Note::Error(tr!(
            "Could not read disk usage: %1",
            error
        )))],
    };
    Group::titled(tr!("Disk"), rows)
}

fn used_fraction(volume: &VolumeUsage) -> f32 {
    if volume.total_bytes == 0 {
        return 0.0;
    }
    let used = volume.total_bytes.saturating_sub(volume.available_bytes);
    (used as f64 / volume.total_bytes as f64) as f32
}

/// 文件夹的「样式」：颜色、小图标、图标、重置。图标整个换掉文件夹的样子，选了它颜色、小图标就不能改。改的是窗口里所有的文件夹。`current` 是单个文件夹时它现在的样式；
/// `unavailable` 是这个盘存不了的原因；`failure` 是上一次改没改成的原因。
fn folder_style_group(
    current: Option<&FolderStyle>,
    unavailable: Option<String>,
    failure: Option<&str>,
) -> Group {
    let editable = unavailable.is_none();
    let icon = current.map(|style| style.icon.as_ref());
    let own_looks = editable && icon.flatten().is_none();
    let mut rows = Vec::new();
    if let Some(reason) = unavailable {
        rows.push(Row::Notice(Note::Hint(reason)));
    } else if let Some(failure) = failure {
        rows.push(Row::Notice(Note::Error(failure.to_owned())));
    }
    rows.extend([
        Row::FolderColor {
            current: current.map(|style| style.color),
            editable: own_looks,
        },
        Row::FolderEmblem {
            current: current.map(|style| style.emblem),
            editable: own_looks,
        },
        Row::FolderIcon {
            note: icon.map(|icon| match icon {
                Some(ChosenIcon::Themed(name)) => name.to_string(),
                Some(ChosenIcon::Picture(picture)) => picture
                    .file_name()
                    .unwrap_or(picture.as_os_str())
                    .to_string_lossy()
                    .into_owned(),
                None => tr!("Default"),
            }),
            editable,
            removable: editable && icon != Some(None),
        },
        Row::FolderReset {
            enabled: editable && current.is_none_or(|style| !style.is_default()),
        },
    ]);
    Group::titled(tr!("Style"), rows)
}

fn aggregate_type_label(aggregate: &FilePropertiesAggregateSnapshot) -> String {
    match aggregate.common_kind {
        Some(FileKind::Directory) => tr!("Folders"),
        Some(FileKind::File) => tr!("Files"),
        Some(FileKind::Symlink) => tr!("Symbolic Links"),
        Some(FileKind::Other) => tr!("Other Items"),
        None => tr!("Multiple Item Types"),
    }
}

/// 没改成的最多列几个。
const FAILURES_SHOWN: usize = 5;

/// 保存中是灰字；失败（含部分失败）是红字。
fn permissions_status(update: &FilePropertiesPermissionUpdate) -> Option<Note> {
    let note = match update {
        FilePropertiesPermissionUpdate::Idle => return None,
        FilePropertiesPermissionUpdate::SavingCurrentItem { .. } => {
            Note::Hint(tr!("Saving permissions..."))
        }
        FilePropertiesPermissionUpdate::SavingTargetSet { .. } => {
            Note::Hint(tr!("Saving permissions for selected items..."))
        }
        FilePropertiesPermissionUpdate::ApplyingToEnclosedItems { .. } => {
            Note::Hint(tr!("Applying permissions to enclosed items..."))
        }
        FilePropertiesPermissionUpdate::BatchCompleted(outcome) if outcome.failures.is_empty() => {
            Note::Hint(tr!(
                "Updated permissions for %1 items.",
                outcome.succeeded_count
            ))
        }
        FilePropertiesPermissionUpdate::BatchCompleted(outcome) => {
            let failures = &outcome.failures;
            let mut lines = vec![tr!(
                "Updated %1 items; %2 items failed.",
                outcome.succeeded_count,
                failures.len()
            )];
            lines.extend(
                failures
                    .iter()
                    .take(FAILURES_SHOWN)
                    .map(|failure| format!("{}  {}", display_path(&failure.path), failure.error)),
            );
            if failures.len() > FAILURES_SHOWN {
                lines.push(tr!("and %1 more", failures.len() - FAILURES_SHOWN));
            }
            Note::Error(lines.join("\n"))
        }
        FilePropertiesPermissionUpdate::Failed(error) => {
            Note::Error(tr!("Could not update permissions: %1", error))
        }
    };
    Some(note)
}

fn permission_subject_label(class: FilePropertiesPermissionClass) -> String {
    match class {
        FilePropertiesPermissionClass::Owner => tr!("Owner"),
        FilePropertiesPermissionClass::Group => tr!("User group"),
        FilePropertiesPermissionClass::Others => tr!("Others"),
    }
}

/// 单选写实际的用户名、组名；多选各项的所有者可能不同，写泛称。
fn permission_subject_note(
    class: FilePropertiesPermissionClass,
    owner: Option<&FilePropertiesOwner>,
) -> String {
    match (class, owner) {
        (FilePropertiesPermissionClass::Owner, Some(owner)) => owner.user.clone(),
        (FilePropertiesPermissionClass::Group, Some(owner)) => owner.group.clone(),
        (FilePropertiesPermissionClass::Owner, None) => tr!("Primary user"),
        (FilePropertiesPermissionClass::Group, None) => tr!("Assigned group"),
        (FilePropertiesPermissionClass::Others, _) => tr!("Other users"),
    }
}

fn display_name(name: &OsStr) -> String {
    name.to_string_lossy().into_owned()
}

/// 只数个数：总大小上面「大小」「占用」两行已经有了。有读不了的子项时注明：数字只算了读得到的部分。
fn display_contents(contents: &FilePropertiesDirectoryContents) -> String {
    let counts = tr!(
        "%1 files, %2 folders",
        contents.file_count,
        contents.directory_count
    );
    if contents.unreadable_entries == 0 {
        counts
    } else {
        tr!("%1 (some contents unreadable)", counts)
    }
}
