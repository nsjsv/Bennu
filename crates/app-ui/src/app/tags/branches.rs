//! 对一支标签做的事：新建、改名（拖成别的下级也是改名）、换色、删除。改名、换色、删除作用到所有带着它的文件：先问搜索服务
//! 是哪些，找到了才动，设置里认名字的那几样（`tag_names`）同时换，一起撤销。没建索引的位置、没插着的盘上的改不到。

use std::path::PathBuf;

use bennu_sidebar::SidebarSection;
use file_core::{tag_in_scope, Tag, TagBranch, TagChange, TagColor, TagEdit, TagName};
use file_operations::QueuedFileOperation;
use file_search::{KnownTags, TagFilter};

use super::{tag_name_error_text, FileBrowser, TagMessage};
use crate::model::Message;
use crate::operation_history::HistoryDirection;
use crate::tag_names::{TagBranchEdit, TagNamesChange};
use crate::tags::next_color;
use crate::task::Task;

/// 在哪里动的：侧栏，「所有标签」那一列，还是设置的「标签」一页。打名字的框、删除前的那一问只在那里出来。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TagSurface {
    Sidebar,
    Page,
    Settings,
}

impl TagSurface {
    pub(crate) fn in_main_window(self) -> bool {
        match self {
            Self::Sidebar | Self::Page => true,
            Self::Settings => false,
        }
    }
}

/// 正给什么打名字。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TagNamingTarget {
    /// 新建一个，`under` 是在哪个下面。
    New {
        under: Option<TagName>,
    },
    Rename(TagBranch),
}

/// 就地打名字的那一行。
#[derive(Debug, Clone)]
pub(crate) struct TagNaming {
    pub(crate) surface: TagSurface,
    pub(crate) target: TagNamingTarget,
    pub(crate) input: String,
    pub(crate) error: Option<String>,
    /// 新建的挑了哪种颜色；没挑时分一个还没人用的。
    picked_color: Option<TagColor>,
}

impl TagNaming {
    pub(crate) fn color(&self, all: &[Tag]) -> TagColor {
        self.picked_color.unwrap_or_else(|| next_color(all))
    }

    /// 打的名字接在哪一层下面。侧栏、那一列里只改这一层自己的名字，设置里一行写着完整的名字，改的也是完整的。
    fn above(&self) -> Option<TagName> {
        match (&self.target, self.surface) {
            (TagNamingTarget::New { under }, _) => under.clone(),
            (TagNamingTarget::Rename(branch), TagSurface::Sidebar | TagSurface::Page) => {
                branch.name.above()
            }
            (TagNamingTarget::Rename(_), TagSurface::Settings) => None,
        }
    }
}

/// 删除前问的那一句要的。
#[derive(Debug, Clone)]
pub(crate) struct TagDeletion {
    pub(crate) surface: TagSurface,
    pub(crate) branch: TagBranch,
    /// 索引里带着它的有几个。
    pub(crate) files: u64,
    pub(crate) has_tags_below: bool,
}

impl FileBrowser {
    /// 改名、换色、删除要靠索引找带着它的文件：索引关着时不给点。
    pub(crate) fn whole_tags_can_change(&self) -> bool {
        self.user_config.search_index_enabled
    }

    pub(crate) fn tag_naming_on(&self, surface: TagSurface) -> Option<&TagNaming> {
        let naming = self.tag_naming.as_ref();
        naming.filter(|naming| naming.surface == surface)
    }

    /// 正在主窗口里就地打名字：键都归那个框。
    pub(crate) fn tag_name_takes_keys(&self) -> bool {
        let naming = self.tag_naming.as_ref();
        naming.is_some_and(|naming| naming.surface.in_main_window())
    }

    pub(super) fn start_naming_tag(
        &mut self,
        surface: TagSurface,
        target: TagNamingTarget,
    ) -> Task<Message> {
        // 点的就是另一个的名字：正打着的那个先照打好的办，和点别处一样。
        let left = match self.tag_naming.take() {
            Some(naming) => self.named(&naming).unwrap_or_else(|_| Task::none()),
            None => Task::none(),
        };
        let input = match (&target, surface) {
            (TagNamingTarget::New { .. }, _) => String::new(),
            (TagNamingTarget::Rename(branch), TagSurface::Sidebar | TagSurface::Page) => {
                branch.name.label().to_owned()
            }
            (TagNamingTarget::Rename(branch), TagSurface::Settings) => {
                branch.name.as_str().to_owned()
            }
        };
        // 打名字的那一行就在它上面那一层的下面，要看得见。
        if let TagNamingTarget::New { under: Some(above) } = &target {
            self.tag_tree.unfold(above.key());
            self.relist_tag_tree();
        }
        let unfolded = match surface {
            TagSurface::Sidebar if self.user_config.sidebar_folded.unfold(SidebarSection::Tags) => {
                self.persist_user_preferences_command()
            }
            TagSurface::Sidebar | TagSurface::Page | TagSurface::Settings => Task::none(),
        };
        self.tag_naming = Some(TagNaming {
            surface,
            target,
            input,
            error: None,
            picked_color: None,
        });
        Task::batch([left, unfolded])
    }

    pub(super) fn type_tag_name(&mut self, input: String) -> Task<Message> {
        if let Some(naming) = &mut self.tag_naming {
            naming.input = input;
            naming.error = None;
        }
        Task::none()
    }

    pub(super) fn pick_new_tag_color(&mut self, color: TagColor) -> Task<Message> {
        if let Some(naming) = &mut self.tag_naming {
            naming.picked_color = Some(color);
            naming.error = None;
        }
        Task::none()
    }

    /// 回车：名字不行就留在框里说为什么。
    pub(super) fn submit_tag_name(&mut self) -> Task<Message> {
        let Some(naming) = self.tag_naming.take() else {
            return Task::none();
        };
        match self.named(&naming) {
            Ok(named) => named,
            Err(error) => {
                self.tag_naming = Some(TagNaming {
                    error: Some(error),
                    ..naming
                });
                Task::none()
            }
        }
    }

    /// 点了别处：名字行就照办，不行就算了，不把人拉回来。
    pub(super) fn leave_tag_name(&mut self, target: &TagNamingTarget) -> Task<Message> {
        let left = self
            .tag_naming
            .take_if(|naming| naming.target == *target)
            .and_then(|naming| self.named(&naming).ok());
        left.unwrap_or_else(Task::none)
    }

    fn named(&mut self, naming: &TagNaming) -> Result<Task<Message>, String> {
        let named = match naming.above() {
            Some(above) => {
                TagName::parse(&naming.input).and_then(|name| above.below(name.as_str()))
            }
            None => TagName::parse(&naming.input),
        };
        let name = named.map_err(tag_name_error_text)?;
        match &naming.target {
            TagNamingTarget::Rename(branch) => self.rename_tag_branch(branch.clone(), name),
            TagNamingTarget::New { .. } => {
                let tag = Tag {
                    color: naming.color(&self.all_tags),
                    name,
                };
                let key = tag.name.key();
                let mut namesakes = self
                    .all_tags
                    .iter()
                    .filter(|known| known.name.key() == key)
                    .peekable();
                // 同名别的颜色是另一个标签，但要自己挑了颜色才算是想要两个。
                let taken = match naming.picked_color {
                    None => namesakes.peek().is_some(),
                    Some(color) => namesakes.any(|known| known.color == color),
                };
                if taken {
                    return Err(already_there(&tag.name));
                }
                self.tag_tree.reveal(&key);
                Ok(self.keep_new_tag(tag))
            }
        }
    }

    /// 新建的记进清单：没有文件带着也列着。
    pub(super) fn keep_new_tag(&mut self, tag: Tag) -> Task<Message> {
        self.user_config.tag_list.keep(tag);
        self.relist_tags();
        self.persist_user_preferences_command()
    }

    fn rename_tag_branch(
        &mut self,
        branch: TagBranch,
        to: TagName,
    ) -> Result<Task<Message>, String> {
        if to == branch.name {
            return Ok(Task::none());
        }
        self.renaming_problem(&branch, &to)?;
        Ok(self.start_branch_edit(TagBranchEdit::Rename { branch, to }))
    }

    /// 改叫 `to` 行不行：连下层在内，不能太长，不能和不跟着走的撞上（合到一起就分不开了）。
    fn renaming_problem(&self, branch: &TagBranch, to: &TagName) -> Result<(), String> {
        for tag in self.all_tags.iter().filter(|tag| branch.holds(tag)) {
            let moved = tag.name.moved_under(&branch.name, to);
            let moved = Tag {
                name: moved.map_err(tag_name_error_text)?,
                color: tag.color,
            };
            let taken = self
                .all_tags
                .iter()
                .any(|other| !branch.holds(other) && other.identity() == moved.identity());
            if taken {
                return Err(already_there(&moved.name));
            }
        }
        Ok(())
    }

    /// 拖着 `branch` 能不能放到 `above` 下面（`None` 是最上层）；本来就在那里的、它自己和自己的下层不能。
    pub(crate) fn tag_can_go_under(&self, branch: &TagBranch, above: Option<&TagName>) -> bool {
        let key = branch.name.key();
        if above.is_some_and(|above| tag_in_scope(&above.key(), &key)) {
            return false;
        }
        let stays = branch.name.above().map(|name| name.key()) == above.map(TagName::key);
        let Ok(to) = placed_under(branch, above) else {
            return false;
        };
        self.whole_tags_can_change() && !stays && self.renaming_problem(branch, &to).is_ok()
    }

    pub(super) fn nest_tag(&mut self, branch: TagBranch, above: Option<TagName>) -> Task<Message> {
        let to = placed_under(&branch, above.as_ref()).expect("放得进才接（`tag_can_go_under`）");
        if let Some(above) = above {
            self.tag_tree.unfold(above.key());
        }
        self.start_branch_edit(TagBranchEdit::Rename { branch, to })
    }

    pub(super) fn recolor_tag(&mut self, branch: TagBranch, to: TagColor) -> Task<Message> {
        let key = branch.name.key();
        let mut own = self.all_tags.iter();
        // 点了它现在的颜色。
        if own.all(|tag| tag.name.key() != key || !branch.holds(tag) || tag.color == to) {
            return Task::none();
        }
        self.start_branch_edit(TagBranchEdit::Recolor { branch, to })
    }

    pub(super) fn ask_to_delete_tag(
        &mut self,
        surface: TagSurface,
        branch: TagBranch,
    ) -> Task<Message> {
        let key = branch.name.key();
        let has_tags_below = self
            .all_tags
            .iter()
            .any(|tag| branch.holds(tag) && tag.name.key() != key);
        self.tag_deletion = Some(TagDeletion {
            surface,
            files: self.known_tags.files(&filter_of(&branch)),
            branch,
            has_tags_below,
        });
        Task::none()
    }

    pub(super) fn confirm_tag_deletion(&mut self) -> Task<Message> {
        match self.tag_deletion.take() {
            Some(deletion) => self.start_branch_edit(TagBranchEdit::Delete(deletion.branch)),
            None => Task::none(),
        }
    }

    /// 先找带着它的文件，找到了才动（[`Self::accept_branch_files`]）。
    fn start_branch_edit(&mut self, edit: TagBranchEdit) -> Task<Message> {
        let filter = filter_of(edit.branch());
        Task::perform(tagged_paths(filter), move |found| {
            Message::Tags(TagMessage::BranchFilesFound {
                edit: edit.clone(),
                found,
            })
        })
    }

    pub(super) fn accept_branch_files(
        &mut self,
        edit: TagBranchEdit,
        found: Result<Vec<PathBuf>, String>,
    ) -> Task<Message> {
        let paths = match found {
            Ok(paths) => paths,
            Err(error) => {
                self.show_global_error(tr!(
                    "The files with this tag could not be found: %1",
                    error
                ));
                return Task::none();
            }
        };
        let change = self.file_change(&edit);
        let names = match TagNamesChange::make(edit, &self.all_tags, &mut self.user_config) {
            Ok(names) => names,
            Err(error) => {
                self.show_global_error(tag_name_error_text(error));
                return Task::none();
            }
        };
        self.follow_tag_names(names.edit());
        let task_id = self
            .operation_queue
            .enqueue(QueuedFileOperation::ChangeTags {
                paths: paths.into(),
                change,
            });
        self.tag_names_changes.insert(task_id, names);
        Task::batch([
            self.persist_user_preferences_command(),
            self.launch_ready_driver(),
        ])
    }

    /// 每个文件上要做的。
    fn file_change(&self, edit: &TagBranchEdit) -> TagChange {
        match edit {
            TagBranchEdit::Rename { branch, to } => TagChange::Rename {
                branch: branch.clone(),
                to: to.clone(),
            },
            TagBranchEdit::Delete(branch) => TagChange::Remove(branch.clone()),
            TagBranchEdit::Recolor { branch, to } => {
                let colors = match branch.color {
                    Some(color) => vec![color],
                    None => TagColor::ALL.to_vec(),
                };
                let recolored = colors.into_iter().filter(|color| color != to).map(|color| {
                    let tag = Tag {
                        name: branch.name.clone(),
                        color,
                    };
                    TagEdit::Recolor(tag, *to)
                });
                TagChange::Edits(recolored.collect())
            }
        }
    }

    /// 撤销、重做整支的改动：设置里的先换回去、换过来，文件由队列里那一项改。
    pub(in crate::app) fn replay_tag_names(
        &mut self,
        names: &TagNamesChange,
        direction: HistoryDirection,
    ) -> Task<Message> {
        names.replay(direction, &mut self.user_config);
        match (direction, names.edit()) {
            (HistoryDirection::Redo, edit) => self.follow_tag_names(edit),
            (HistoryDirection::Undo, TagBranchEdit::Rename { branch, to }) => {
                let back = TagBranchEdit::Rename {
                    branch: TagBranch {
                        name: to.clone(),
                        color: branch.color,
                    },
                    to: branch.name.clone(),
                };
                self.follow_tag_names(&back);
            }
            (HistoryDirection::Undo, TagBranchEdit::Recolor { .. } | TagBranchEdit::Delete(_)) => {
                self.relist_tags()
            }
        }
        self.persist_user_preferences_command()
    }

    /// 名单照改完的样子重列，正按它找着的搜索跟着换名字。
    fn follow_tag_names(&mut self, edit: &TagBranchEdit) {
        foresee(&mut self.known_tags, edit);
        if let TagBranchEdit::Rename { branch, to } = edit {
            let tabs = self.panes.iter_mut().flat_map(|pane| &mut pane.tabs);
            for search in tabs.filter_map(|tab| tab.location.search_mut()) {
                search.filters.tags.rename(&filter_of(branch), to);
            }
        }
        self.relist_tags();
    }
}

/// 索引过一会儿才跟上：先照改完的样子列，不让旧名字多留一会儿再没。各有几个等它推新的来。
fn foresee(known: &mut KnownTags, edit: &TagBranchEdit) {
    let branch = edit.branch();
    match edit {
        TagBranchEdit::Rename { to, .. } => {
            let old = branch.name.key();
            for tag in known.tags.iter_mut().filter(|tag| branch.holds(tag)) {
                // 太长的在问行不行的时候就拦下了。
                if let Ok(moved) = tag.name.moved_under(&branch.name, to) {
                    tag.name = moved;
                }
            }
            if branch.color.is_some() {
                return;
            }
            for of_branch in &mut known.branches {
                if tag_in_scope(&of_branch.scope, &old) {
                    of_branch.scope.replace_range(..old.len(), &to.key());
                }
            }
            known
                .branches
                .sort_by(|left, right| left.scope.cmp(&right.scope));
        }
        TagBranchEdit::Recolor { to, .. } => {
            let key = branch.name.key();
            for tag in &mut known.tags {
                if tag.name.key() == key && branch.holds(tag) {
                    tag.color = *to;
                }
            }
        }
        TagBranchEdit::Delete(_) => known.tags.retain(|tag| !branch.holds(tag)),
    }
}

fn placed_under(
    branch: &TagBranch,
    above: Option<&TagName>,
) -> Result<TagName, file_core::TagNameError> {
    match above {
        Some(above) => above.below(branch.name.label()),
        None => TagName::parse(branch.name.label()),
    }
}

/// 侧栏一行说的是哪一支。
pub(crate) fn branch_of(filter: &TagFilter) -> TagBranch {
    TagBranch {
        name: TagName::parse(&filter.name).expect("标签名的一段或几段也是标签名"),
        color: filter.color,
    }
}

pub(super) fn filter_of(branch: &TagBranch) -> TagFilter {
    TagFilter {
        name: branch.name.as_str().to_owned(),
        color: branch.color,
    }
}

fn already_there(name: &TagName) -> String {
    tr!("There is already a tag “%1”", name.as_str())
}

async fn tagged_paths(filter: TagFilter) -> Result<Vec<PathBuf>, String> {
    let socket = file_search::default_socket_path().map_err(|error| error.to_string())?;
    file_search::tagged_paths_via_socket(&socket, filter)
        .await
        .map_err(|error| match error {
            file_search::SearchError::ProtocolIo(_) => {
                tr!("The search service is not running; start it on the Search settings page")
            }
            error => error.to_string(),
        })
}
