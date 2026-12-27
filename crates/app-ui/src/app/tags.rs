//! 标签。文件上有哪些只存在文件的扩展属性里（`file_core::tags`），这里不留副本：改完靠文件夹监视器换上新条目，不受监视的
//! 搜索结果按做完的结果换。改标签都进文件操作队列，能撤销。
//!
//! 列得出来的标签是搜索服务数出来的加上清单里建过的（`bennu_sidebar::TagList`），变了就重列一次（[`FileBrowser::relist_tags`]）。

use std::path::PathBuf;
use std::sync::Arc;

use file_core::{FileTagChange, Tag, TagBranch, TagChange, TagColor, TagEdit, TagName};
use file_operations::{FileOperationCompletion, FileOperationOutcome, QueuedFileOperation};
use file_search::{KnownTags, TagFilter};

pub(crate) use file_search::find_query::tag_name_error_text;

use super::FileBrowser;
use crate::model::search::TagsView;
use crate::model::{Message, PathBatch};
use crate::tag_names::TagBranchEdit;
use crate::task::Task;

mod branches;
mod editor;
mod lines;
mod menu;
mod selection;
mod sidebar;

pub(crate) use branches::{branch_of, TagDeletion, TagNaming, TagNamingTarget, TagSurface};
pub(crate) use editor::{TagEditorMessage, TagEditorRow, TagEditorState};
pub(crate) use lines::TagLine;
pub(crate) use menu::MenuTags;
pub(crate) use selection::{SelectionTags, TagPresence, TargetTags};
pub(crate) use sidebar::row_filter;

#[derive(Debug, Clone)]
pub(crate) enum TagMessage {
    /// 打开右键菜单时对选中项读的标签。
    MenuTagsRead {
        opening: u64,
        targets: Arc<[PathBuf]>,
        tags: TargetTags,
    },
    /// 菜单里点了一个标签：选中的全都有就都去掉，否则都加上。菜单不关。
    MenuTagToggled(Tag),
    /// 打开「标签…」小浮窗：选中的那些（右键菜单、快捷键），或者属性窗口看着的那些。
    SelectionEditorRequested,
    EditorRequested(Arc<[PathBuf]>),
    EditorTagsRead {
        targets: Arc<[PathBuf]>,
        tags: TargetTags,
    },
    Editor(TagEditorMessage),
    /// 搜索服务推来的：索引里有哪些标签、各几个文件。
    KnownTagsChanged(KnownTags),
    /// 侧栏点了一行：搜带着这一支标签的文件和文件夹。按着 Ctrl 时加进当前搜索（都要有），已在里面就去掉。
    SidebarTagOpened(TagFilter),
    SidebarTagOpenedInNewTab(TagFilter),
    /// 「所有标签」：旁边多一列全部标签的那一页。
    AllTagsOpened,
    AllTagsOpenedInNewTab,
    /// 那一列里点了一个。
    PageTagPicked(TagFilter),
    /// 正看着标签时文件上面那一条：不要有这个；要有的几个在「都要有」和「有一个就行」之间换；拉出别的筛选。
    TagExcluded(TagFilter),
    TagJoinTurned,
    PageFiltersOpened,
    /// 一行右边的箭头：展开或收起它的下层（`TagTreeRow::key`）。侧栏和「所有标签」那一列一起。
    FoldToggled(String),
    /// 侧栏「标签」的小标题：收起、展开整组。
    SidebarSectionToggled,
    /// 拖到 `above` 下面，`None` 是最上层。
    Nested {
        branch: TagBranch,
        above: Option<TagName>,
    },
    /// 在不在侧栏里列，按比较写法说是哪个。
    ShownInSidebar(String, bool),
    /// 放进右键菜单那一排、拿出来。
    FavoriteToggled(Tag),
    /// 设置里拖过以后全部标签的先后。
    Arranged(Vec<Tag>),
    /// 常用的拖过以后的先后。
    FavoritesArranged(Vec<Tag>),
    NamingStarted(TagSurface, TagNamingTarget),
    NamingInputChanged(String),
    NamingColorPicked(TagColor),
    NamingSubmitted,
    /// 正给它打名字时点了别处。
    NamingLeft(TagNamingTarget),
    NamingCanceled,
    Recolored(TagBranch, TagColor),
    DeletionRequested(TagSurface, TagBranch),
    DeletionConfirmed,
    DeletionCanceled,
    /// 要整支改的标签在哪些文件上。
    BranchFilesFound {
        edit: TagBranchEdit,
        found: Result<Vec<PathBuf>, String>,
    },
}

impl FileBrowser {
    pub(super) fn handle_tag_message(&mut self, message: TagMessage) -> Task<Message> {
        match message {
            TagMessage::MenuTagsRead {
                opening,
                targets,
                tags,
            } => self.accept_menu_tags(opening, targets, tags),
            TagMessage::MenuTagToggled(tag) => self.toggle_menu_tag(tag),
            TagMessage::SelectionEditorRequested => {
                let targets = self.operation_targets();
                Task::perform(async move { targets.paths().into() }, |targets| {
                    Message::Tags(TagMessage::EditorRequested(targets))
                })
            }
            TagMessage::EditorRequested(targets) => self.open_tag_editor(targets),
            TagMessage::EditorTagsRead { targets, tags } => self.accept_editor_tags(targets, tags),
            TagMessage::Editor(message) => self.handle_tag_editor_message(message),
            TagMessage::KnownTagsChanged(known) => {
                self.known_tags = known;
                self.relist_tags();
                Task::none()
            }
            TagMessage::SidebarTagOpened(filter) => self.open_sidebar_tag(filter),
            TagMessage::SidebarTagOpenedInNewTab(filter) => {
                self.open_tags_in_new_tab(TagsView::One, filter.into())
            }
            TagMessage::AllTagsOpened => self.open_all_tags(),
            TagMessage::AllTagsOpenedInNewTab => {
                self.open_tags_in_new_tab(TagsView::All, Default::default())
            }
            TagMessage::PageTagPicked(filter) => self.pick_tag_on_page(filter),
            TagMessage::TagExcluded(tag) => {
                self.refine_search(|search| search.filters.tags.exclude(tag))
            }
            TagMessage::TagJoinTurned => {
                self.refine_search(|search| search.filters.tags.turn_join())
            }
            TagMessage::PageFiltersOpened => {
                self.prepare_search();
                Task::none()
            }
            TagMessage::FoldToggled(key) => self.toggle_tag_fold(key),
            TagMessage::SidebarSectionToggled => self.toggle_sidebar_tags(),
            TagMessage::Nested { branch, above } => self.nest_tag(branch, above),
            TagMessage::ShownInSidebar(key, shown) => {
                self.user_config.tag_list.show_in_sidebar(&key, shown);
                self.tag_list_changed()
            }
            TagMessage::FavoriteToggled(tag) => {
                self.user_config.tag_list.toggle_favorite(tag);
                self.tag_list_changed()
            }
            TagMessage::Arranged(shown) => {
                self.user_config.sidebar_order.arrange_tags(&shown);
                self.tag_list_changed()
            }
            TagMessage::FavoritesArranged(shown) => {
                self.user_config.tag_list.arrange_favorites(&shown);
                self.tag_list_changed()
            }
            TagMessage::NamingStarted(surface, target) => self.start_naming_tag(surface, target),
            TagMessage::NamingInputChanged(input) => self.type_tag_name(input),
            TagMessage::NamingColorPicked(color) => self.pick_new_tag_color(color),
            TagMessage::NamingSubmitted => self.submit_tag_name(),
            TagMessage::NamingLeft(target) => self.leave_tag_name(&target),
            TagMessage::NamingCanceled => {
                self.tag_naming = None;
                Task::none()
            }
            TagMessage::Recolored(branch, color) => self.recolor_tag(branch, color),
            TagMessage::DeletionRequested(surface, branch) => {
                self.ask_to_delete_tag(surface, branch)
            }
            TagMessage::DeletionConfirmed => self.confirm_tag_deletion(),
            TagMessage::DeletionCanceled => {
                self.tag_deletion = None;
                Task::none()
            }
            TagMessage::BranchFilesFound { edit, found } => self.accept_branch_files(edit, found),
        }
    }

    pub(super) fn tag_list_changed(&mut self) -> Task<Message> {
        self.relist_tags();
        self.persist_user_preferences_command()
    }

    /// 给 `targets` 照 `edits` 改标签；没有要改的什么都不做。
    pub(in crate::app) fn edit_tags(
        &mut self,
        targets: Arc<[PathBuf]>,
        edits: Vec<TagEdit>,
    ) -> Task<Message> {
        if edits.is_empty() {
            return Task::none();
        }
        self.enqueue_file_operation(QueuedFileOperation::ChangeTags {
            paths: targets,
            change: TagChange::Edits(edits),
        })
    }

    /// 队列里一批标签改完了：不受监视的位置（搜索结果）照结果换上新标签，文件夹里的由监视器换。没改成的说为什么。
    pub(super) fn accept_tags_changed(
        &mut self,
        task_id: u64,
        changed: PathBatch,
        completion: FileOperationCompletion,
    ) -> Task<Message> {
        self.operation_queue.clear_terminal_task(task_id);
        let retagged = self.replace_search_result_tags(changed_tags(&completion));
        let reread = match &completion {
            FileOperationCompletion::Failed { error, .. } => {
                self.show_global_error(error.clone());
                self.reread_editor_tags()
            }
            FileOperationCompletion::Succeeded(_)
            | FileOperationCompletion::Canceled(_)
            | FileOperationCompletion::RenameRejected { .. } => Task::none(),
        };
        Task::batch([
            retagged,
            reread,
            report_changed_paths_command(changed),
            self.accept_finished_task(task_id, completion),
            // 改标签一批接一批：这一批完了轮到下一批。
            self.launch_ready_driver(),
        ])
    }
}

/// 改成了的。没开始做就停下的一个都没有。
fn changed_tags(completion: &FileOperationCompletion) -> &[FileTagChange] {
    match completion {
        FileOperationCompletion::Succeeded(FileOperationOutcome::TagsChanged { changes })
        | FileOperationCompletion::Canceled(FileOperationOutcome::TagsChanged { changes })
        | FileOperationCompletion::Failed {
            partial_outcome: FileOperationOutcome::TagsChanged { changes },
            ..
        } => changes,
        _ => &[],
    }
}

/// 写完马上告诉搜索服务：侧栏的标签和搜索结果不用等它监听到变化后的静默和退避。服务没在跑就算了，监听或它起来时的
/// 全量检查迟早会看到。
fn report_changed_paths_command(changed: PathBatch) -> Task<Message> {
    Task::future(async move {
        let paths = changed.paths().collect();
        if let Ok(socket_path) = file_search::default_socket_path() {
            let _ = file_search::report_changed_paths_via_socket(&socket_path, paths).await;
        }
    })
    .discard()
}

#[cfg(test)]
#[path = "tags_tests.rs"]
mod tests;
