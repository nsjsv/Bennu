//! 列表的列、排序与隐藏文件：三种视图按同一个顺序显示，换排序只在内存里重排，不重扫。
//! 列、默认列宽、点列头的三态与主程序列表一致（主程序 `ListColumnKind` / `ListSortPreference`）。

use bennu_localization::tr;
use file_core::scan::ScanOptions;
use file_core::{sort_entries, DirectoryEntry, SortDirection, SortField};

use super::{DirectoryListing, PickerSession, SessionEffect};

/// 列表的列（主程序默认显示的那几列；搜索结果多一列「位置」，不要「类型」，与主程序同）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ListColumn {
    Name,
    Location,
    Modified,
    Size,
    Kind,
}

impl ListColumn {
    const IN_FOLDER: [Self; 4] = [Self::Name, Self::Modified, Self::Size, Self::Kind];
    const IN_SEARCH: [Self; 4] = [Self::Name, Self::Location, Self::Modified, Self::Size];

    pub(crate) fn label(self) -> String {
        match self {
            Self::Name => tr!("Name"),
            Self::Location => tr!("Location"),
            Self::Modified => tr!("Modified Time"),
            Self::Size => tr!("Size"),
            Self::Kind => tr!("Kind"),
        }
    }

    /// 主程序默认列宽；按比例分整行宽度。
    pub(crate) fn width(self) -> f32 {
        match self {
            Self::Name => 320.0,
            Self::Location => 200.0,
            Self::Modified => 168.0,
            Self::Size | Self::Kind => 96.0,
        }
    }

    /// 能不能按它排：「位置」不能（结果按相关度或别的列排）。
    pub(crate) fn sort_field(self) -> Option<SortField> {
        match self {
            Self::Name => Some(SortField::Name),
            Self::Modified => Some(SortField::Modified),
            Self::Size => Some(SortField::Size),
            Self::Kind => Some(SortField::Kind),
            Self::Location => None,
        }
    }
}

/// 排序：哪一列、哪个方向。文件夹总在前面。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ListSort {
    pub(crate) field: SortField,
    pub(crate) direction: SortDirection,
}

impl Default for ListSort {
    fn default() -> Self {
        Self {
            field: SortField::Name,
            direction: SortDirection::Ascending,
        }
    }
}

impl ListSort {
    /// 点列头：同一列 升序 → 降序 → 回到名称升序；换列从升序起。
    fn select_column(&mut self, column: ListColumn) {
        let Some(field) = column.sort_field() else {
            return;
        };
        if self.field != field {
            *self = Self {
                field,
                direction: SortDirection::Ascending,
            };
            return;
        }
        match self.direction {
            SortDirection::Ascending => self.direction = SortDirection::Descending,
            SortDirection::Descending => *self = Self::default(),
        }
    }

    /// 这一列是排序列时的方向。
    pub(crate) fn direction_of(self, column: ListColumn) -> Option<SortDirection> {
        (column.sort_field() == Some(self.field)).then_some(self.direction)
    }

    /// 搜索结果点列头：同一列 升序 → 降序 → 回到相关度（`None`）；换列从升序起。
    fn search_cycle(current: Option<Self>, column: ListColumn) -> Option<Self> {
        let field = column.sort_field()?;
        match current {
            Some(sort) if sort.field == field => match sort.direction {
                SortDirection::Ascending => Some(Self {
                    field,
                    direction: SortDirection::Descending,
                }),
                SortDirection::Descending => None,
            },
            _ => Some(Self {
                field,
                direction: SortDirection::Ascending,
            }),
        }
    }

    pub(crate) fn storage_values(self) -> (&'static str, &'static str) {
        let field = match self.field {
            SortField::Name => "name",
            SortField::Modified => "modified",
            SortField::Size => "size",
            SortField::Kind => "kind",
            SortField::Changed => "changed",
        };
        let direction = match self.direction {
            SortDirection::Ascending => "ascending",
            SortDirection::Descending => "descending",
        };
        (field, direction)
    }

    /// portal.toml 里的值 → 排序；认不出的回落名称升序。
    pub(crate) fn from_storage_values(field: Option<&str>, direction: Option<&str>) -> Self {
        let field = match field {
            Some("modified") => SortField::Modified,
            Some("size") => SortField::Size,
            Some("kind") => SortField::Kind,
            _ => return Self::default(),
        };
        let direction = match direction {
            Some("descending") => SortDirection::Descending,
            _ => SortDirection::Ascending,
        };
        Self { field, direction }
    }

    fn scan_options(self) -> ScanOptions {
        ScanOptions {
            sort_field: self.field,
            sort_direction: self.direction,
            directories_first: true,
            ..ScanOptions::default()
        }
    }

    pub(super) fn sort(self, entries: &mut [DirectoryEntry]) {
        sort_entries(entries, &self.scan_options());
    }
}

impl PickerSession {
    pub(crate) fn list_sort(&self) -> ListSort {
        self.list_sort
    }

    pub(crate) fn shows_hidden(&self) -> bool {
        self.show_hidden
    }

    /// 列表现在的列：搜索结果有「位置」、没有「类型」。
    pub(crate) fn list_columns(&self) -> [ListColumn; 4] {
        match self.location.search() {
            Some(_) => ListColumn::IN_SEARCH,
            None => ListColumn::IN_FOLDER,
        }
    }

    /// 根列表现在怎么排：文件夹里按记住的列；搜索结果没点过列头时按相关度（`None`）。
    pub(crate) fn active_sort(&self) -> Option<ListSort> {
        match self.location.search() {
            Some(_) => self.search.sort,
            None => Some(self.list_sort),
        }
    }

    /// 按现在的排法排根列表的内容；相关度 = 结果来时的先后。
    pub(super) fn sort_root_entries(&self, entries: &mut [DirectoryEntry]) {
        match self.active_sort() {
            Some(sort) => sort.sort(entries),
            None => entries.sort_by_key(DirectoryEntry::discovery_index),
        }
    }

    /// 点列头：重排已经读到的全部内容（根列表、展开的、各栏），选中按路径不变。搜索结果的排法
    /// 只管这次搜索，不记。
    pub(super) fn sort_column_clicked(&mut self, column: ListColumn) -> SessionEffect {
        if self.location.search().is_some() {
            self.search.sort = ListSort::search_cycle(self.search.sort, column);
            let mut listing = std::mem::replace(&mut self.listing, DirectoryListing::Pending);
            if let DirectoryListing::Ready(entries) = &mut listing {
                self.sort_root_entries(entries);
            }
            self.listing = listing;
            self.refresh_rows();
            return SessionEffect::VerifyScrollbarLayout;
        }
        self.list_sort.select_column(column);
        let sort = self.list_sort;
        if let DirectoryListing::Ready(entries) = &mut self.listing {
            sort.sort(entries);
        }
        for state in self.expansions.values_mut() {
            if let DirectoryListing::Ready(entries) = &mut state.listing {
                sort.sort(entries);
            }
        }
        self.refresh_rows();
        SessionEffect::VerifyScrollbarLayout
    }

    /// Ctrl+H：隐藏文件一直在读到的内容里，开关只改显示，立刻生效。
    pub(super) fn hidden_files_toggled(&mut self) -> SessionEffect {
        self.show_hidden = !self.show_hidden;
        self.refresh_rows();
        SessionEffect::VerifyScrollbarLayout
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicking_a_header_cycles_ascending_descending_then_back_to_name() {
        let mut sort = ListSort::default();
        sort.select_column(ListColumn::Size);
        assert_eq!(
            sort.direction_of(ListColumn::Size),
            Some(SortDirection::Ascending)
        );
        sort.select_column(ListColumn::Size);
        assert_eq!(
            sort.direction_of(ListColumn::Size),
            Some(SortDirection::Descending)
        );
        sort.select_column(ListColumn::Size);
        assert_eq!(sort, ListSort::default());
        sort.select_column(ListColumn::Name);
        assert_eq!(
            sort.direction_of(ListColumn::Name),
            Some(SortDirection::Descending)
        );
    }

    #[test]
    fn storage_values_round_trip_and_unknown_values_fall_back_to_name() {
        for sort in [
            ListSort::default(),
            ListSort {
                field: SortField::Modified,
                direction: SortDirection::Descending,
            },
            ListSort {
                field: SortField::Size,
                direction: SortDirection::Ascending,
            },
        ] {
            let (field, direction) = sort.storage_values();
            assert_eq!(
                ListSort::from_storage_values(Some(field), Some(direction)),
                sort
            );
        }
        assert_eq!(
            ListSort::from_storage_values(Some("weird"), Some("descending")),
            ListSort::default()
        );
        assert_eq!(
            ListSort::from_storage_values(None, None),
            ListSort::default()
        );
    }
}
