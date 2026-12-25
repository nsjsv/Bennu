//! 单独选过的排序：哪个文件夹（和回收站）用自己的，没选过的用默认排序。全程序一份，几个窗格看同一个
//! 文件夹时顺序一样。选的和默认一样就不记：以后改了默认，它跟着走。

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;

use bennu_state::{FolderSortChange, StoredFolderSort};
use file_core::{ScanOptions, SortDirection, SortField};

use super::{BrowserLocation, ListSortPreference};
use crate::config::{
    sort_direction_config_value, sort_direction_from_config_value, sort_field_config_value,
    sort_field_from_config_value,
};

/// 回收站在库里的写法；文件夹写的是绝对路径，不会和它一样。
const STORED_TRASH: &[u8] = b"trash:";

/// 能单独记排序的位置。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum SortedPlace {
    Folder(PathBuf),
    Trash,
}

impl SortedPlace {
    /// 一个位置的根层。搜索结果按那次搜索自己的顺序，局域网里的主机没有可排的，都没有。
    pub(crate) fn of_location(location: &BrowserLocation) -> Option<Self> {
        match location {
            BrowserLocation::Directory(directory) | BrowserLocation::Administrator(directory) => {
                Some(Self::Folder(directory.clone()))
            }
            BrowserLocation::Trash => Some(Self::Trash),
            BrowserLocation::Search(_) | BrowserLocation::Network(_) => None,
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

#[derive(Debug, Clone, Default)]
pub(crate) struct FolderSorts {
    chosen: HashMap<SortedPlace, ListSortPreference>,
    /// 改了还没交给后台写的；写的时候取那一刻的样子，所以只记是哪几个位置。
    unsaved: HashSet<SortedPlace>,
    /// 后台正在写一批。同时只写一批，后改的不会被先改的盖掉。
    saving: bool,
}

impl FolderSorts {
    pub(crate) fn from_stored(stored: Vec<StoredFolderSort>) -> Self {
        Self {
            chosen: chosen_sorts(stored),
            ..Self::default()
        }
    }

    /// `place` 的列表按什么排：`base` 里的是默认排序，单独选过的换成它自己的。
    pub(crate) fn scan_options(
        &self,
        place: Option<&SortedPlace>,
        base: &ScanOptions,
    ) -> ScanOptions {
        let sort = self.sort_of(place, ListSortPreference::of(base));
        ScanOptions {
            sort_field: sort.field,
            sort_direction: sort.direction,
            ..base.clone()
        }
    }

    pub(crate) fn sort_of(
        &self,
        place: Option<&SortedPlace>,
        default: ListSortPreference,
    ) -> ListSortPreference {
        place
            .and_then(|place| self.chosen.get(place))
            .copied()
            .unwrap_or(default)
    }

    pub(crate) fn is_chosen(&self, place: &SortedPlace) -> bool {
        self.chosen.contains_key(place)
    }

    /// `place` 按 `choice` 换。和现在的一样时返回 `false`，什么都没变。
    pub(crate) fn choose(
        &mut self,
        place: &SortedPlace,
        choice: SortChoice,
        default: ListSortPreference,
    ) -> bool {
        let current = self.sort_of(Some(place), default);
        let next = match choice {
            SortChoice::Field(field) => ListSortPreference { field, ..current },
            SortChoice::Direction(direction) => ListSortPreference {
                direction,
                ..current
            },
            SortChoice::HeaderClick(field) => after_header_click(current, field, default),
            SortChoice::Default => default,
        };
        let was_chosen = self.is_chosen(place);
        if next == default {
            self.chosen.remove(place);
        } else {
            self.chosen.insert(place.clone(), next);
        }
        if next != current || was_chosen != self.is_chosen(place) {
            self.unsaved.insert(place.clone());
        }
        next != current
    }

    /// 要写进库的一批；没有要写的、上一批还没写完时没有。
    pub(crate) fn start_saving(&mut self) -> Option<Vec<FolderSortChange>> {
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
    pub(crate) fn take_unsaved(&mut self) -> Vec<FolderSortChange> {
        self.unsaved
            .drain()
            .map(|place| match self.chosen.get(&place) {
                Some(sort) => FolderSortChange::Remember(stored_folder_sort(&place, *sort)),
                None => FolderSortChange::Forget(place.stored()),
            })
            .collect()
    }

    /// 换上别的窗口存下的，返回排序变了的位置。自己有改动还没写完时不换：写完那一下会再读一次。
    pub(crate) fn adopt(&mut self, stored: Vec<StoredFolderSort>) -> Vec<SortedPlace> {
        if self.saving || !self.unsaved.is_empty() {
            return Vec::new();
        }
        let before = std::mem::replace(&mut self.chosen, chosen_sorts(stored));
        before
            .keys()
            .chain(self.chosen.keys())
            .collect::<HashSet<_>>()
            .into_iter()
            .filter(|place| before.get(place) != self.chosen.get(place))
            .cloned()
            .collect()
    }
}

/// 库里的。读不懂的（以后的版本写的列）当没选过，不动库里那一行。
fn chosen_sorts(stored: Vec<StoredFolderSort>) -> HashMap<SortedPlace, ListSortPreference> {
    stored
        .into_iter()
        .filter_map(|sort| {
            let preference = ListSortPreference {
                field: sort_field_from_config_value(&sort.field)?,
                direction: sort_direction_from_config_value(&sort.direction)?,
            };
            Some((SortedPlace::from_stored(sort.place), preference))
        })
        .collect()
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

/// `sort` 在库里的样子。
fn stored_folder_sort(place: &SortedPlace, sort: ListSortPreference) -> StoredFolderSort {
    StoredFolderSort {
        place: place.stored(),
        field: sort_field_config_value(sort.field).to_owned(),
        direction: sort_direction_config_value(sort.direction).to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAMES: ListSortPreference = ListSortPreference {
        field: SortField::Name,
        direction: SortDirection::Ascending,
    };
    const NEWEST: ListSortPreference = ListSortPreference {
        field: SortField::Modified,
        direction: SortDirection::Descending,
    };

    fn downloads() -> SortedPlace {
        SortedPlace::Folder(PathBuf::from("/home/user/Downloads"))
    }

    fn sort_newest_first(sorts: &mut FolderSorts, place: &SortedPlace) {
        assert!(sorts.choose(place, SortChoice::Field(SortField::Modified), NAMES));
        assert!(sorts.choose(
            place,
            SortChoice::Direction(SortDirection::Descending),
            NAMES
        ));
    }

    #[test]
    fn a_folder_sorted_like_the_default_follows_the_default_again() {
        let mut sorts = FolderSorts::default();
        sort_newest_first(&mut sorts, &downloads());
        assert_eq!(sorts.sort_of(Some(&downloads()), NAMES), NEWEST);

        assert!(sorts.choose(&downloads(), SortChoice::Default, NAMES));
        assert!(!sorts.is_chosen(&downloads()));
        assert_eq!(sorts.sort_of(Some(&downloads()), NEWEST), NEWEST);
        assert!(!sorts.choose(&downloads(), SortChoice::Field(SortField::Name), NAMES));
        assert!(!sorts.is_chosen(&downloads()));
    }

    #[test]
    fn every_header_click_changes_the_order_whatever_the_default_is() {
        for default in [NAMES, NEWEST] {
            for field in [SortField::Name, SortField::Modified, SortField::Size] {
                let mut sorts = FolderSorts::default();
                for _ in 0..5 {
                    let click = SortChoice::HeaderClick(field);
                    assert!(sorts.choose(&downloads(), click, default));
                }
            }
        }
        let mut sorts = FolderSorts::default();
        let after_clicks = [(); 3].map(|()| {
            sorts.choose(
                &downloads(),
                SortChoice::HeaderClick(SortField::Size),
                NEWEST,
            );
            sorts.sort_of(Some(&downloads()), NEWEST)
        });
        let by_size = |direction| ListSortPreference {
            field: SortField::Size,
            direction,
        };
        assert_eq!(
            after_clicks,
            [
                by_size(SortDirection::Ascending),
                by_size(SortDirection::Descending),
                NEWEST
            ]
        );
    }

    #[test]
    fn what_is_saved_reads_back_as_the_same_places() {
        let odd = SortedPlace::Folder(PathBuf::from(OsString::from_vec(b"/x/\xff".to_vec())));
        let places = [downloads(), odd, SortedPlace::Trash];
        let mut sorts = FolderSorts::default();
        for place in &places {
            sort_newest_first(&mut sorts, place);
        }
        let stored = sorts
            .start_saving()
            .unwrap()
            .into_iter()
            .map(|change| match change {
                FolderSortChange::Remember(sort) => sort,
                FolderSortChange::Forget(place) => panic!("{place:?} 没有恢复默认"),
            })
            .collect();
        let read = FolderSorts::from_stored(stored);
        for place in &places {
            assert_eq!(read.sort_of(Some(place), NAMES), NEWEST);
        }
    }

    #[test]
    fn a_change_made_while_saving_waits_for_the_next_save_and_is_not_overwritten() {
        let mut sorts = FolderSorts::default();
        sort_newest_first(&mut sorts, &downloads());
        let first = sorts.start_saving().unwrap();
        sorts.choose(&downloads(), SortChoice::Default, NAMES);
        assert_eq!(sorts.start_saving(), None);
        // 这时读到的是第一批写下的：换上就把刚选的冲掉了。
        let stored = first
            .into_iter()
            .map(|change| match change {
                FolderSortChange::Remember(sort) => sort,
                FolderSortChange::Forget(place) => panic!("{place:?} 没有恢复默认"),
            })
            .collect::<Vec<_>>();
        assert_eq!(sorts.adopt(stored.clone()), []);
        assert!(!sorts.is_chosen(&downloads()));

        sorts.finish_saving();
        assert_eq!(
            sorts.start_saving(),
            Some(vec![FolderSortChange::Forget(downloads().stored())])
        );
        sorts.finish_saving();
        assert_eq!(sorts.adopt(stored), [downloads()]);
        assert_eq!(sorts.sort_of(Some(&downloads()), NAMES), NEWEST);
    }
}
