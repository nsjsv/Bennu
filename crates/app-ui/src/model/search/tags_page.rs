//! 标签这一页：一个标签里的东西，像进了一个文件夹；或者所有标签，旁边多一列全部标签，点哪个看哪个。两样都是按标签找出来的
//! 结果，只是不像在搜索：地址栏写标签名，照文件夹的顺序排，筛选条要用时才出来。

use file_core::{ScanOptions, SortDirection, SortField};
use file_search::{SearchOrder, SearchSortDirection, SearchSortField, TagFilters};

use super::{SearchDirectoryScope, SearchFilterPresetState, SearchWorkspaceState};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TagsView {
    One,
    All,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TagsPage {
    view: TagsView,
    /// 没点表头时怎么排：进来那一刻文件夹的顺序。
    order: SearchOrder,
    /// 光标进过搜索框，筛选条出来了。
    filters_open: bool,
}

impl SearchWorkspaceState {
    /// 换成标签这一页，看 `tags` 里的东西；`folder_order` 是文件夹现在怎么排。
    pub(crate) fn show_tags(
        &mut self,
        view: TagsView,
        tags: TagFilters,
        folder_order: &ScanOptions,
    ) {
        self.tags_page = Some(TagsPage {
            view,
            order: like_folders(folder_order),
            filters_open: false,
        });
        self.start_over_with(tags);
    }

    pub(crate) fn tags_view(&self) -> Option<TagsView> {
        self.tags_page.as_ref().map(|page| page.view)
    }

    /// 标签这一页换一种看法，看着的东西不变：旁边那一列出来、收起。
    pub(crate) fn turn_tags_view(&mut self, view: TagsView) {
        if let Some(page) = &mut self.tags_page {
            page.view = view;
        }
    }

    /// 筛选条露着：搜索一直露着，标签这一页要用时才出来。
    pub(crate) fn shows_filters(&self) -> bool {
        self.tags_page.as_ref().is_none_or(|page| page.filters_open)
    }

    pub(crate) fn open_filters(&mut self) {
        if let Some(page) = &mut self.tags_page {
            page.filters_open = true;
        }
    }

    /// 标签这一页收起筛选条，打的字、选的条件都不要了，回到整个标签；没有可收的是 false。
    pub(crate) fn close_filters(&mut self) -> bool {
        let Some(page) = self.tags_page.as_mut().filter(|page| page.filters_open) else {
            return false;
        };
        page.filters_open = false;
        let tags = std::mem::take(&mut self.filters.tags);
        self.start_over_with(tags);
        true
    }

    fn start_over_with(&mut self, tags: TagFilters) {
        self.replace_input_immediately(String::new());
        self.filters = SearchFilterPresetState {
            tags,
            ..Default::default()
        };
        self.root
            .select_scope(SearchDirectoryScope::AllIndexedLocations);
    }

    /// 筛过：标签这一页看着的标签是在哪儿，不算筛选。
    pub(crate) fn is_filtered(&self) -> bool {
        self.filters != self.unfiltered()
    }

    pub(crate) fn reset_filters(&mut self) {
        self.filters = self.unfiltered();
    }

    fn unfiltered(&self) -> SearchFilterPresetState {
        let tags = match self.tags_page {
            Some(_) => self.filters.tags.clone(),
            None => TagFilters::default(),
        };
        SearchFilterPresetState {
            tags,
            ..Default::default()
        }
    }

    /// 看着的那个标签拿掉了：没有哪个标签可看，就是一次平常的搜索。
    pub(super) fn leave_page_of_no_tag(&mut self) {
        if self.tags_view() == Some(TagsView::One) && self.filters.tags.is_empty() {
            self.tags_page = None;
        }
    }

    /// 没点表头时的顺序。打了字要找的，和搜索一样最像的排前面。
    pub(super) fn unchosen_order(&self) -> SearchOrder {
        match &self.tags_page {
            Some(page) if self.input.trim().is_empty() => page.order,
            Some(_) | None => SearchOrder::Relevance,
        }
    }
}

/// 索引里没有状态改变时间，按它排时照修改时间。
fn like_folders(options: &ScanOptions) -> SearchOrder {
    SearchOrder::Field {
        field: match options.sort_field {
            SortField::Name => SearchSortField::Name,
            SortField::Size => SearchSortField::Size,
            SortField::Kind => SearchSortField::Kind,
            SortField::Modified | SortField::Changed => SearchSortField::Modified,
        },
        direction: match options.sort_direction {
            SortDirection::Ascending => SearchSortDirection::Ascending,
            SortDirection::Descending => SearchSortDirection::Descending,
        },
        directories_first: options.directories_first,
    }
}
