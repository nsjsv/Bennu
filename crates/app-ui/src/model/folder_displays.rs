//! 每个文件夹（和回收站）单独改过的显示方式：视图、排序、分组。没改过的用默认的。全程序一份。
//!
//! 一样东西听谁的：自己改过的，再是最近的、给子文件夹定过的上级，最后是默认。选的和没单独改时会用的一样就
//! 不记：以后改了默认，它跟着走。

use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::ops::Bound;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use bennu_state::{DisplayScope, FolderDisplayChange, StoredFolderDisplay};
use file_core::{SortDirection, SortField};
use file_operations::{path_after_completed_migrations, CompletedPathMigrations};

use super::{BrowserLocation, BrowserViewMode, FileGroupingMode, ListSortPreference};
use crate::config::{
    browser_view_mode_config_value, browser_view_mode_from_config_value,
    sort_direction_config_value, sort_direction_from_config_value, sort_field_config_value,
    sort_field_from_config_value,
};

/// 回收站在库里的写法；文件夹写的是绝对路径，不会和它一样。
const STORED_TRASH: &[u8] = b"trash:";

/// 能单独记显示方式的位置。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum RememberedPlace {
    Folder(PathBuf),
    Trash,
}

impl RememberedPlace {
    /// 一个位置的根层。搜索结果按那次搜索自己的来，局域网里的主机没有可排的，都没有。
    pub(crate) fn of_location(location: &BrowserLocation) -> Option<Self> {
        match location {
            BrowserLocation::Directory(directory) | BrowserLocation::Administrator(directory) => {
                Some(Self::Folder(directory.clone()))
            }
            BrowserLocation::Trash => Some(Self::Trash),
            BrowserLocation::Search(_) | BrowserLocation::Network(_) => None,
        }
    }

    /// 回收站里没有子文件夹可去。
    pub(crate) fn folder(&self) -> Option<&Path> {
        match self {
            Self::Folder(folder) => Some(folder),
            Self::Trash => None,
        }
    }

    fn stored(&self) -> Vec<u8> {
        match self {
            Self::Folder(directory) => directory.as_os_str().as_bytes().to_vec(),
            Self::Trash => STORED_TRASH.to_vec(),
        }
    }

    fn from_stored(place: Vec<u8>) -> Self {
        if place == STORED_TRASH {
            Self::Trash
        } else {
            Self::Folder(PathBuf::from(OsString::from_vec(place)))
        }
    }
}

/// 一个文件夹怎么显示。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FolderDisplay {
    pub(crate) view_mode: BrowserViewMode,
    pub(crate) sort: ListSortPreference,
    pub(crate) grouping: FileGroupingMode,
}

/// 菜单里、表头上选的。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SortChoice {
    Field(SortField),
    Direction(SortDirection),
    /// 点表头：别的列从升序开始；同一列升序、降序、回到默认轮着来。
    HeaderClick(SortField),
    /// 不再单独记，跟着默认排序。
    Default,
}

/// 菜单里、设置里改的，和存取的回话。
#[derive(Debug, Clone)]
pub(crate) enum FolderDisplayMessage {
    /// 正用着的标签换一种视图，这个文件夹以后也用它。
    ViewChosen(BrowserViewMode),
    SortChosen(RememberedPlace, SortChoice),
    GroupingChosen(RememberedPlace, FileGroupingMode),
    /// 这个文件夹下面的子文件夹也像现在看到的这样。
    GivenToSubfolders(PathBuf),
    /// 没单独改过的都像这里现在看到的这样。
    MadeDefault(RememberedPlace),
    /// 撤掉在这里改过的。
    Forgotten(RememberedPlace),
    /// 设置里选的默认。
    DefaultChosen(FolderDisplay),
    Saved(Result<(), String>),
    /// 重读的（别的 Bennu 进程可能改过）。
    StoredRead(Result<Vec<StoredFolderDisplay>, String>),
}

/// 一个位置自己改过的几样。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct OwnDisplay {
    view_mode: Option<BrowserViewMode>,
    sort: Option<ListSortPreference>,
    grouping: Option<FileGroupingMode>,
}

impl OwnDisplay {
    /// `display` 里和 `inherited` 不一样的几样。
    fn differing(display: FolderDisplay, inherited: FolderDisplay) -> Self {
        Self {
            view_mode: (display.view_mode != inherited.view_mode).then_some(display.view_mode),
            sort: (display.sort != inherited.sort).then_some(display.sort),
            grouping: (display.grouping != inherited.grouping).then_some(display.grouping),
        }
    }

    /// 三样都有才算一整份。
    fn whole(self) -> Option<FolderDisplay> {
        Some(FolderDisplay {
            view_mode: self.view_mode?,
            sort: self.sort?,
            grouping: self.grouping?,
        })
    }
}

impl From<FolderDisplay> for OwnDisplay {
    fn from(display: FolderDisplay) -> Self {
        Self {
            view_mode: Some(display.view_mode),
            sort: Some(display.sort),
            grouping: Some(display.grouping),
        }
    }
}

/// 库里的一行。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct StoredRow {
    place: RememberedPlace,
    scope: DisplayScope,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct FolderDisplays {
    // 按路径排着：一个文件夹和它下面的挨在一起，找出来不用把记着的全看一遍。
    own: BTreeMap<RememberedPlace, OwnDisplay>,
    /// 给下面所有子文件夹定的，按定的那个文件夹记；它自己不算在里面。
    subfolders: BTreeMap<PathBuf, FolderDisplay>,
    /// 改了还没交给后台写的；写的时候取那一刻的样子，所以只记是哪几行。
    unsaved: HashSet<StoredRow>,
    /// 后台正在写一批。同时只写一批，后改的不会被先改的盖掉。
    saving: bool,
}

impl FolderDisplays {
    pub(crate) fn from_stored(stored: Vec<StoredFolderDisplay>) -> Self {
        let mut displays = Self::default();
        displays.replace_with(stored);
        displays
    }

    /// 上级给 `place` 定的。
    fn given_from_above(&self, place: &RememberedPlace) -> Option<&FolderDisplay> {
        let mut above = place.folder()?.ancestors().skip(1);
        above.find_map(|folder| self.subfolders.get(folder))
    }

    /// `place` 没单独改时用的。
    pub(crate) fn inherited(
        &self,
        place: &RememberedPlace,
        default: FolderDisplay,
    ) -> FolderDisplay {
        self.given_from_above(place).copied().unwrap_or(default)
    }

    pub(crate) fn display_of(
        &self,
        place: &RememberedPlace,
        default: FolderDisplay,
    ) -> FolderDisplay {
        let inherited = self.inherited(place, default);
        let own = self.own.get(place).copied().unwrap_or_default();
        FolderDisplay {
            view_mode: own.view_mode.unwrap_or(inherited.view_mode),
            sort: own.sort.unwrap_or(inherited.sort),
            grouping: own.grouping.unwrap_or(inherited.grouping),
        }
    }

    pub(crate) fn sort_of(
        &self,
        place: &RememberedPlace,
        default: ListSortPreference,
    ) -> ListSortPreference {
        let own = self.own.get(place).and_then(|own| own.sort);
        own.or_else(|| Some(self.given_from_above(place)?.sort))
            .unwrap_or(default)
    }

    pub(crate) fn has_own_sort(&self, place: &RememberedPlace) -> bool {
        self.own.get(place).is_some_and(|own| own.sort.is_some())
    }

    /// `place` 这里什么都没定：自己的、给子文件夹的都没有。
    pub(crate) fn follows_default(&self, place: &RememberedPlace) -> bool {
        !self.own.contains_key(place)
            && (place.folder()).is_none_or(|folder| !self.subfolders.contains_key(folder))
    }

    /// `place` 以后这样显示。
    pub(crate) fn remember(
        &mut self,
        place: &RememberedPlace,
        display: FolderDisplay,
        default: FolderDisplay,
    ) {
        let own = OwnDisplay::differing(display, self.inherited(place, default));
        self.set_own(place, own);
    }

    pub(crate) fn choose_sort(
        &mut self,
        place: &RememberedPlace,
        choice: SortChoice,
        default: FolderDisplay,
    ) {
        let current = self.display_of(place, default);
        let inherited = self.inherited(place, default).sort;
        let sort = match choice {
            SortChoice::Field(field) => ListSortPreference {
                field,
                ..current.sort
            },
            SortChoice::Direction(direction) => ListSortPreference {
                direction,
                ..current.sort
            },
            SortChoice::HeaderClick(field) => after_header_click(current.sort, field, inherited),
            SortChoice::Default => inherited,
        };
        self.remember(place, FolderDisplay { sort, ..current }, default);
    }

    /// 撤掉在 `place` 定的：自己的、给子文件夹的。
    pub(crate) fn forget(&mut self, place: &RememberedPlace) {
        self.set_own(place, OwnDisplay::default());
        if let Some(folder) = place.folder() {
            self.set_subfolders(folder, None);
        }
    }

    /// `folder` 下面的子文件夹都这样显示，它们自己定过的不算了。
    pub(crate) fn remember_for_subfolders(
        &mut self,
        folder: &Path,
        display: FolderDisplay,
        default: FolderDisplay,
    ) {
        for row in self.rows_below(folder).collect::<Vec<_>>() {
            self.set(&row, OwnDisplay::default());
        }
        let place = RememberedPlace::Folder(folder.to_path_buf());
        let already = display == self.inherited(&place, default);
        self.set_subfolders(folder, (!already).then_some(display));
    }

    /// `folder` 下面的子文件夹是不是都这样显示。
    pub(crate) fn subfolders_look_like(
        &self,
        folder: &Path,
        display: FolderDisplay,
        default: FolderDisplay,
    ) -> bool {
        let given = self.subfolders.get(folder).copied().unwrap_or_else(|| {
            self.inherited(&RememberedPlace::Folder(folder.to_path_buf()), default)
        });
        given == display && self.rows_below(folder).next().is_none()
    }

    /// `folder` 下面记着的，它自己不算。
    fn rows_below<'a>(&'a self, folder: &'a Path) -> impl Iterator<Item = StoredRow> + 'a {
        self.rows_from(folder)
            .filter(move |row| row.place.folder() != Some(folder))
    }

    /// `folder` 自己和它下面记着的。
    fn rows_from<'a>(&'a self, folder: &'a Path) -> impl Iterator<Item = StoredRow> + 'a {
        let own = self
            .own
            .range(RememberedPlace::Folder(folder.to_path_buf())..)
            .take_while(move |(place, _)| {
                place.folder().is_some_and(|path| path.starts_with(folder))
            })
            .map(|(place, _)| (place.clone(), DisplayScope::Own));
        let subfolders = self
            .subfolders
            .range::<Path, _>((Bound::Included(folder), Bound::Unbounded))
            .take_while(move |(path, _)| path.starts_with(folder))
            .map(|(path, _)| RememberedPlace::Folder(path.clone()))
            .map(|place| (place, DisplayScope::Subfolders));
        own.chain(subfolders)
            .map(|(place, scope)| StoredRow { place, scope })
    }

    fn set_own(&mut self, place: &RememberedPlace, own: OwnDisplay) {
        let before = match own == OwnDisplay::default() {
            true => self.own.remove(place),
            false => self.own.insert(place.clone(), own),
        };
        if before.unwrap_or_default() != own {
            self.unsaved.insert(StoredRow {
                place: place.clone(),
                scope: DisplayScope::Own,
            });
        }
    }

    fn set_subfolders(&mut self, folder: &Path, display: Option<FolderDisplay>) {
        let before = match display {
            Some(display) => self.subfolders.insert(folder.to_path_buf(), display),
            None => self.subfolders.remove(folder),
        };
        if before != display {
            self.unsaved.insert(StoredRow {
                place: RememberedPlace::Folder(folder.to_path_buf()),
                scope: DisplayScope::Subfolders,
            });
        }
    }

    /// 文件夹改了名、移走了：记的跟着它走。先全取出来再放：一批里两个文件夹可以互相换名字。
    pub(crate) fn follow(&mut self, migrations: &CompletedPathMigrations) {
        let moved = migrations
            .iter()
            .flat_map(|migration| self.rows_from(migration.source()))
            .collect::<HashSet<_>>();
        let taken = moved
            .into_iter()
            .map(|row| {
                let display = self.remembered(&row).expect("刚列出来的");
                self.set(&row, OwnDisplay::default());
                (row, display)
            })
            .collect::<Vec<_>>();
        for (row, display) in taken {
            let folder = row.place.folder().expect("搬走的都是文件夹");
            let now = path_after_completed_migrations(folder, migrations);
            let place = RememberedPlace::Folder(now);
            self.set(&StoredRow { place, ..row }, display);
        }
    }

    fn remembered(&self, row: &StoredRow) -> Option<OwnDisplay> {
        match row.scope {
            DisplayScope::Own => self.own.get(&row.place).copied(),
            DisplayScope::Subfolders => (row.place.folder())
                .and_then(|folder| self.subfolders.get(folder))
                .map(|display| OwnDisplay::from(*display)),
        }
    }

    /// 一样都没有就是忘掉。
    fn set(&mut self, row: &StoredRow, display: OwnDisplay) {
        match row.scope {
            DisplayScope::Own => self.set_own(&row.place, display),
            DisplayScope::Subfolders => {
                let folder = row.place.folder().expect("只有文件夹有子文件夹");
                self.set_subfolders(folder, display.whole());
            }
        }
    }

    /// 要写进库的一批；没有要写的、上一批还没写完时没有。
    pub(crate) fn start_saving(&mut self) -> Option<Vec<FolderDisplayChange>> {
        if self.saving || self.unsaved.is_empty() {
            return None;
        }
        self.saving = true;
        Some(self.take_unsaved())
    }

    pub(crate) fn finish_saving(&mut self) {
        self.saving = false;
    }

    pub(crate) fn is_saving(&self) -> bool {
        self.saving
    }

    /// 关程序时最后一次提交带上的。
    pub(crate) fn take_unsaved(&mut self) -> Vec<FolderDisplayChange> {
        std::mem::take(&mut self.unsaved)
            .into_iter()
            .map(|row| match self.remembered(&row) {
                Some(display) => FolderDisplayChange::Remember(stored_row(&row, display)),
                None => FolderDisplayChange::Forget {
                    place: row.place.stored(),
                    scope: row.scope,
                },
            })
            .collect()
    }

    /// 换上别的窗口存下的。自己有改动还没写完时不换：写完那一下会再读一次。
    pub(crate) fn adopt(&mut self, stored: Vec<StoredFolderDisplay>) {
        if !self.saving && self.unsaved.is_empty() {
            self.replace_with(stored);
        }
    }

    /// 读不懂的（以后的版本写的）当没改过，不动库里那一行。
    fn replace_with(&mut self, stored: Vec<StoredFolderDisplay>) {
        self.own.clear();
        self.subfolders.clear();
        for row in stored {
            let place = RememberedPlace::from_stored(row.place);
            let display = OwnDisplay {
                view_mode: (row.view_mode.as_deref()).and_then(browser_view_mode_from_config_value),
                sort: (row.sort_field.as_deref())
                    .and_then(sort_field_from_config_value)
                    .zip((row.sort_direction.as_deref()).and_then(sort_direction_from_config_value))
                    .map(|(field, direction)| ListSortPreference { field, direction }),
                grouping: (row.grouping.as_deref()).and_then(FileGroupingMode::from_config_value),
            };
            match row.scope {
                DisplayScope::Own if display == OwnDisplay::default() => {}
                DisplayScope::Own => {
                    self.own.insert(place, display);
                }
                DisplayScope::Subfolders => {
                    if let (RememberedPlace::Folder(folder), Some(display)) =
                        (place, display.whole())
                    {
                        self.subfolders.insert(folder, display);
                    }
                }
            }
        }
    }
}

/// 点一次表头之后的排序。回到默认那一步要是还排这一列（默认就是它），改成升序：点了总有变化。
fn after_header_click(
    current: ListSortPreference,
    field: SortField,
    default: ListSortPreference,
) -> ListSortPreference {
    let ascending = ListSortPreference {
        field,
        direction: SortDirection::Ascending,
    };
    if current.field != field {
        return ascending;
    }
    match current.direction {
        SortDirection::Ascending => ListSortPreference {
            field,
            direction: SortDirection::Descending,
        },
        SortDirection::Descending if default.field == field => ascending,
        SortDirection::Descending => default,
    }
}

/// `display` 在库里的样子。
fn stored_row(row: &StoredRow, display: OwnDisplay) -> StoredFolderDisplay {
    let sort = display.sort;
    StoredFolderDisplay {
        place: row.place.stored(),
        scope: row.scope,
        view_mode: (display.view_mode).map(|mode| browser_view_mode_config_value(mode).to_owned()),
        sort_field: sort.map(|sort| sort_field_config_value(sort.field).to_owned()),
        sort_direction: sort.map(|sort| sort_direction_config_value(sort.direction).to_owned()),
        grouping: (display.grouping).map(|mode| mode.config_value().to_owned()),
    }
}

#[cfg(test)]
#[path = "folder_displays_tests.rs"]
mod tests;
