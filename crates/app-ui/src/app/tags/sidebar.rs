//! 标签当地方去：点侧栏的一行看带着它的东西，「所有标签」是旁边多一列全部标签的那一页。

use bennu_sidebar::TagTreeRow;
use file_search::{TagFilter, TagFilters};

use super::lines::tag_lines;
use super::FileBrowser;
use crate::model::search::TagsView;
use crate::model::{BrowserLocation, Message, NavigationMode};
use crate::task::Task;

/// 点这一行看什么：这一支，哪种颜色都算（同名不同色合成一行）。
pub(crate) fn row_filter(row: &TagTreeRow) -> TagFilter {
    TagFilter {
        name: row.scope.clone(),
        color: None,
    }
}

impl FileBrowser {
    /// 标签、清单、先后变了：各处列的都重算一次，画的时候只用。
    pub(in crate::app) fn relist_tags(&mut self) {
        let config = &self.user_config;
        let all = config.tag_list.all(&self.known_tags.tags);
        self.all_tags = bennu_sidebar::tags_in_order(&all, &config.sidebar_order);
        self.tag_lines = tag_lines(&self.all_tags, &self.known_tags, &config.tag_list);
        self.relist_tag_tree();
        self.relist_editor();
    }

    /// 只有展开的变了：别处的不用重算。
    pub(super) fn relist_tag_tree(&mut self) {
        let config = &self.user_config;
        self.tag_tree
            .relist(&self.all_tags, &config.tag_list, &config.sidebar_order);
    }

    pub(super) fn toggle_tag_fold(&mut self, key: String) -> Task<Message> {
        self.tag_tree.toggle_fold(key);
        self.relist_tag_tree();
        Task::none()
    }

    pub(super) fn toggle_sidebar_tags(&mut self) -> Task<Message> {
        let folded = &mut self.user_config.sidebar_tags_folded;
        *folded = !*folded;
        self.persist_user_preferences_command()
    }

    /// 点了侧栏的一行：去看带着这一支标签的文件和文件夹。按着 Ctrl 时加进当前搜索，已在里面就去掉。
    pub(super) fn open_sidebar_tag(&mut self, filter: TagFilter) -> Task<Message> {
        if self.keyboard_modifiers.control() && self.active_search().is_some() {
            return self.toggle_search_tag(filter);
        }
        self.go_to_tags(TagsView::One, filter.into())
    }

    /// 「所有标签」：正看着一个标签时看着的不换，只是旁边多出那一列。
    pub(super) fn open_all_tags(&mut self) -> Task<Message> {
        let on_tags = self.active_search().filter(|it| it.tags_view().is_some());
        let shown = on_tags.map(|search| search.filters.tags.clone());
        self.go_to_tags(TagsView::All, shown.unwrap_or_default())
    }

    /// 中键：在新标签页里看；Esc 退出去时在主目录。
    pub(super) fn open_tags_in_new_tab(
        &mut self,
        view: TagsView,
        tags: TagFilters,
    ) -> Task<Message> {
        let opened = self.open_directory_in_new_tab(self.home_dir.clone());
        Task::batch([opened, self.go_to_tags(view, tags)])
    }

    /// 和进文件夹一样：在哪儿都去得了，后退回得来。看着的就是这些标签时只换看法，不重新找。
    fn go_to_tags(&mut self, view: TagsView, tags: TagFilters) -> Task<Message> {
        if let Some(search) = self.active_search_mut() {
            if search.tags_view().is_some() && search.filters.tags == tags {
                search.turn_tags_view(view);
                return Task::none();
            }
        }
        let origin = match self.active_search() {
            Some(search) => search.origin().to_path_buf(),
            // 回收站、局域网里没有文件夹：Esc 退出去时在主目录。
            None => (self.tab().current_directory())
                .unwrap_or(&self.home_dir)
                .to_path_buf(),
        };
        let mut search = self.new_search(origin);
        search.show_tags(view, tags, &self.options);
        let session_id = search.session_id();
        let entered = self.enter_location(
            BrowserLocation::Search(Box::new(search)),
            NavigationMode::RecordHistory,
        );
        Task::batch([entered, self.restart_search(session_id)])
    }

    /// 「所有标签」那一列里点了一个：旁边换成带着它的。还在这一页上，不记进历史。
    pub(super) fn pick_tag_on_page(&mut self, filter: TagFilter) -> Task<Message> {
        if self.keyboard_modifiers.control() {
            return self.toggle_search_tag(filter);
        }
        self.refine_search(|search| search.filters.tags = filter.into())
    }
}
