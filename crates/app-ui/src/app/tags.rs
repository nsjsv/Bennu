//! 标签：右键菜单里的勾选、编辑标签对话框、写进文件和写完的提示、搜索服务推来的已知标签、
//! 侧栏点标签去搜索。标签本身只存在文件的扩展属性里（`file_core::tags`），这里不留副本：
//! 改完靠文件夹监视器换上新条目，不受监视的搜索结果按写完的报告换。

use std::collections::BTreeMap;
use std::path::PathBuf;

use file_core::{TagAccessError, TagChange, TagChangeReport, TagName};
use iced::Task;

use super::FileBrowser;
use crate::model::{ContextMenuState, Message};
use crate::tags::{TagColor, TagColors};

#[derive(Debug, Clone)]
pub(crate) enum TagMessage {
    /// 打开右键菜单时对选中项读的标签。
    MenuTagsRead {
        targets: Vec<PathBuf>,
        tags: SelectionTags,
    },
    /// 菜单里点了一个标签：选中的全都有就都去掉，否则都加上。
    MenuTagToggled(TagName),
    /// 打开编辑对话框（右键菜单「编辑标签…」、属性窗口「编辑…」、快捷键）。
    EditorRequested(Vec<PathBuf>),
    EditorTagsRead {
        targets: Vec<PathBuf>,
        tags: SelectionTags,
    },
    EditorInputChanged(String),
    /// 输入框回车，或点了一个补全。
    EditorTagAdded(String),
    EditorTagRemoved(TagName),
    /// 点了标签前的圆点：展开或收起它的颜色。
    EditorColorsToggled(TagName),
    EditorColorChosen(TagName, TagColor),
    EditorConfirmed,
    Written(Box<TagChangeReport>),
    /// 搜索服务推来的已知标签（索引里出现过的全部标签名）。
    KnownTagsChanged(Vec<String>),
    /// 侧栏点了一个标签：搜带这个标签的文件和文件夹。
    SidebarTagOpened(TagName),
    SidebarTagMenuRequested(TagName),
    SidebarTagColorChosen(TagName, TagColor),
}

/// 一批条目各有哪些标签。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SelectionTags {
    pub(crate) items: usize,
    /// 每个标签有几项；同一个标签不同大小写算一个，留第一次见到的写法。按名字排好。
    pub(crate) counts: Vec<(TagName, usize)>,
    /// 存不了或读不了标签的有几项（FAT U 盘、网络共享、没权限）。
    pub(crate) unavailable: usize,
}

/// 菜单、对话框里一个标签的状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TagPresence {
    All,
    Some,
    None,
}

impl SelectionTags {
    /// 阻塞：每个文件一次 `getxattr`。
    pub(crate) fn read(paths: &[PathBuf]) -> Self {
        let mut counts: BTreeMap<String, (TagName, usize)> = BTreeMap::new();
        let mut unavailable = 0;
        for path in paths {
            match file_core::read_tags(path) {
                Ok(tags) => {
                    for tag in tags {
                        counts.entry(tag.key()).or_insert((tag, 0)).1 += 1;
                    }
                }
                Err(_) => unavailable += 1,
            }
        }
        Self {
            items: paths.len(),
            counts: counts.into_values().collect(),
            unavailable,
        }
    }

    pub(crate) fn presence(&self, tag: &TagName) -> TagPresence {
        let key = tag.key();
        match self.counts.iter().find(|(known, _)| known.key() == key) {
            Some((_, count)) if *count == self.items => TagPresence::All,
            Some(_) => TagPresence::Some,
            None => TagPresence::None,
        }
    }

    /// 一项都存不了标签：菜单里那一组灰掉写明原因。
    pub(crate) fn none_can_hold_tags(&self) -> bool {
        self.items > 0 && self.unavailable == self.items
    }

    pub(crate) fn tags(&self) -> impl Iterator<Item = &TagName> {
        self.counts.iter().map(|(tag, _)| tag)
    }
}

/// 点一下标签行的效果：全都有就都去掉，否则（没有、部分有）都加上。
pub(crate) fn toggle_change(selection: &SelectionTags, tag: &TagName) -> TagChange {
    match selection.presence(tag) {
        TagPresence::All => TagChange {
            add: Vec::new(),
            remove: vec![tag.clone()],
        },
        TagPresence::Some | TagPresence::None => TagChange {
            add: vec![tag.clone()],
            remove: Vec::new(),
        },
    }
}

/// 右键菜单这一批的标签：打开菜单那一刻的选中项和已知标签，选中项的标签读到前是 None。
#[derive(Debug, Clone, Default)]
pub(crate) struct MenuTags {
    pub(crate) targets: Vec<PathBuf>,
    pub(crate) read: Option<SelectionTags>,
    pub(crate) known: Vec<TagName>,
    pub(crate) colors: TagColors,
}

/// 编辑标签对话框。改动先记着，「完成」时一次写进全部文件。
#[derive(Debug, Clone)]
pub(crate) struct TagEditorState {
    pub(crate) targets: Vec<PathBuf>,
    /// 打开时读到的；读到前是 None。
    pub(crate) original: Option<SelectionTags>,
    pub(crate) added: Vec<TagName>,
    pub(crate) removed: Vec<TagName>,
    pub(crate) input: String,
    pub(crate) input_error: Option<String>,
    /// 改过的颜色，「完成」时存进设置。
    pub(crate) colors: TagColors,
    pub(crate) colors_open: Option<TagName>,
    pub(crate) known: Vec<TagName>,
}

/// 编辑对话框里列出的一个标签。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EditedTag {
    pub(crate) tag: TagName,
    pub(crate) presence: TagPresence,
}

impl TagEditorState {
    /// 现在的样子：原有的去掉删了的，加上新加的（新加的算全都有）。
    pub(crate) fn tags(&self) -> Vec<EditedTag> {
        let Some(original) = &self.original else {
            return Vec::new();
        };
        let removed = |tag: &TagName| self.removed.iter().any(|gone| gone.key() == tag.key());
        let mut tags = original
            .tags()
            .filter(|tag| !removed(tag))
            .map(|tag| EditedTag {
                tag: tag.clone(),
                presence: if self.added.iter().any(|added| added.key() == tag.key()) {
                    TagPresence::All
                } else {
                    original.presence(tag)
                },
            })
            .collect::<Vec<_>>();
        for tag in &self.added {
            if !tags.iter().any(|edited| edited.tag.key() == tag.key()) {
                tags.push(EditedTag {
                    tag: tag.clone(),
                    presence: TagPresence::All,
                });
            }
        }
        tags
    }

    /// 输入框下面的补全：已知标签里名字以输入开头（不分大小写）、还没在列表里的，最多几个。
    pub(crate) fn suggestions(&self) -> Vec<&TagName> {
        let typed = file_core::tag_key(self.input.trim());
        if typed.is_empty() {
            return Vec::new();
        }
        let shown = self.tags();
        self.known
            .iter()
            .filter(|tag| tag.key().starts_with(&typed))
            .filter(|tag| !shown.iter().any(|edited| edited.tag.key() == tag.key()))
            .take(EDITOR_SUGGESTION_LIMIT)
            .collect()
    }

    fn add(&mut self, tag: TagName) {
        self.removed.retain(|gone| gone.key() != tag.key());
        if !self.added.iter().any(|added| added.key() == tag.key()) {
            self.added.push(tag);
        }
    }

    fn remove(&mut self, tag: TagName) {
        self.added.retain(|added| added.key() != tag.key());
        let was_there = self
            .original
            .as_ref()
            .is_some_and(|original| original.presence(&tag) != TagPresence::None);
        if was_there && !self.removed.iter().any(|gone| gone.key() == tag.key()) {
            self.removed.push(tag);
        }
    }

    fn change(&self) -> TagChange {
        TagChange {
            add: self.added.clone(),
            remove: self.removed.clone(),
        }
    }
}

const EDITOR_SUGGESTION_LIMIT: usize = 6;

/// 子菜单里最多列这么多个标签；再多的在编辑对话框里。
pub(crate) const MENU_TAG_LIMIT: usize = 12;

impl FileBrowser {
    pub(super) fn handle_tag_message(&mut self, message: TagMessage) -> Task<Message> {
        match message {
            TagMessage::MenuTagsRead { targets, tags } => {
                if let Some(ContextMenuState::FileArea(menu)) = &mut self.context_menu {
                    if menu.tags.targets == targets {
                        menu.tags.read = Some(tags);
                    }
                }
                Task::none()
            }
            TagMessage::MenuTagToggled(tag) => {
                let Some(ContextMenuState::FileArea(menu)) = self.context_menu.take() else {
                    return Task::none();
                };
                let Some(read) = &menu.tags.read else {
                    return Task::none();
                };
                let change = toggle_change(read, &tag);
                self.ensure_tag_colors(&change.add);
                Task::batch([
                    write_tags_command(menu.tags.targets.clone(), change),
                    self.persist_user_preferences_command(),
                ])
            }
            TagMessage::EditorRequested(targets) => self.open_tag_editor(targets),
            TagMessage::EditorTagsRead { targets, tags } => {
                if let Some(editor) = &mut self.tag_editor {
                    if editor.targets == targets {
                        editor.original = Some(tags);
                    }
                }
                Task::none()
            }
            TagMessage::EditorInputChanged(input) => {
                if let Some(editor) = &mut self.tag_editor {
                    editor.input = input;
                    editor.input_error = None;
                }
                Task::none()
            }
            TagMessage::EditorTagAdded(input) => {
                if let Some(editor) = &mut self.tag_editor {
                    match TagName::parse(&input) {
                        Ok(tag) => {
                            if !editor.colors.has_color(&tag) {
                                let color = editor.colors.next_color();
                                editor.colors.set(&tag, color);
                            }
                            editor.add(tag);
                            editor.input.clear();
                            editor.input_error = None;
                        }
                        Err(error) => editor.input_error = Some(tag_name_error_text(error)),
                    }
                }
                Task::none()
            }
            TagMessage::EditorTagRemoved(tag) => {
                if let Some(editor) = &mut self.tag_editor {
                    editor.remove(tag);
                }
                Task::none()
            }
            TagMessage::EditorColorsToggled(tag) => {
                if let Some(editor) = &mut self.tag_editor {
                    editor.colors_open = match &editor.colors_open {
                        Some(open) if open.key() == tag.key() => None,
                        _ => Some(tag),
                    };
                }
                Task::none()
            }
            TagMessage::EditorColorChosen(tag, color) => {
                if let Some(editor) = &mut self.tag_editor {
                    editor.colors.set(&tag, color);
                    editor.colors_open = None;
                }
                Task::none()
            }
            TagMessage::EditorConfirmed => {
                let Some(editor) = self.tag_editor.take() else {
                    return Task::none();
                };
                self.user_config.tag_colors = editor.colors.clone();
                let change = editor.change();
                let write = if change.add.is_empty() && change.remove.is_empty() {
                    Task::none()
                } else {
                    write_tags_command(editor.targets, change)
                };
                Task::batch([write, self.persist_user_preferences_command()])
            }
            TagMessage::Written(report) => self.accept_tags_written(*report),
            TagMessage::KnownTagsChanged(names) => {
                self.known_tags = names
                    .iter()
                    .filter_map(|name| TagName::parse(name).ok())
                    .collect();
                Task::none()
            }
            TagMessage::SidebarTagOpened(tag) => {
                self.context_menu = None;
                let filters = crate::model::SearchFilterPresetState {
                    required_tags: vec![tag.as_str().to_owned()],
                    ..Default::default()
                };
                self.open_search_with(String::new(), filters)
            }
            TagMessage::SidebarTagMenuRequested(tag) => {
                self.context_menu = Some(ContextMenuState::SidebarTag(
                    crate::model::SidebarTagContextMenuState {
                        tag,
                        position: self.cursor_or_origin(),
                    },
                ));
                Task::none()
            }
            TagMessage::SidebarTagColorChosen(tag, color) => {
                self.context_menu = None;
                self.user_config.tag_colors.set(&tag, color);
                self.persist_user_preferences_command()
            }
        }
    }

    /// 右键菜单打开时：记下这一刻的选中项、已知标签、颜色，起一次读（选中项各有哪些标签），
    /// 读到了子菜单才列出勾。
    pub(super) fn read_menu_tags(&mut self) -> Task<Message> {
        let targets = self.selected_paths_for_operation();
        let known = self.known_tags.clone();
        let colors = self.user_config.tag_colors.clone();
        let Some(ContextMenuState::FileArea(menu)) = &mut self.context_menu else {
            return Task::none();
        };
        if menu.target.is_none() || targets.is_empty() {
            return Task::none();
        }
        menu.tags = MenuTags {
            targets: targets.clone(),
            read: None,
            known,
            colors,
        };
        read_selection_tags_command(targets, |targets, tags| TagMessage::MenuTagsRead {
            targets,
            tags,
        })
    }

    pub(super) fn open_tag_editor(&mut self, targets: Vec<PathBuf>) -> Task<Message> {
        self.context_menu = None;
        if targets.is_empty() {
            return Task::none();
        }
        self.tag_editor = Some(TagEditorState {
            targets: targets.clone(),
            original: None,
            added: Vec::new(),
            removed: Vec::new(),
            input: String::new(),
            input_error: None,
            colors: self.user_config.tag_colors.clone(),
            colors_open: None,
            known: self.known_tags.clone(),
        });
        Task::batch([
            read_selection_tags_command(targets, |targets, tags| TagMessage::EditorTagsRead {
                targets,
                tags,
            }),
            iced::widget::operation::focus(tag_editor_input_id()),
            // 从属性窗口打开时对话框在主窗口里，把主窗口叫到前面。
            iced::window::gain_focus(self.main_window),
        ])
    }

    /// 在菜单里新加的标签（没设过颜色的）按顺序取一个颜色。
    fn ensure_tag_colors(&mut self, tags: &[TagName]) {
        for tag in tags {
            if !self.user_config.tag_colors.has_color(tag) {
                let color = self.user_config.tag_colors.next_color();
                self.user_config.tag_colors.set(tag, color);
            }
        }
    }

    /// 写完：不受监视的位置（搜索结果）按报告换上新标签；文件夹里的由监视器换。没改成的
    /// 按原因各说一句。
    fn accept_tags_written(&mut self, report: TagChangeReport) -> Task<Message> {
        let reported = report_changed_paths_command(
            report
                .changed
                .iter()
                .map(|(path, _)| path.clone())
                .collect(),
        );
        let retagged = Task::batch([self.replace_search_result_tags(&report.changed), reported]);
        if report.failed.is_empty() {
            return retagged;
        }
        let mut reasons: Vec<(String, usize)> = Vec::new();
        for (_, error) in &report.failed {
            let reason = tag_access_error_text(error);
            match reasons.iter_mut().find(|(known, _)| *known == reason) {
                Some((_, count)) => *count += 1,
                None => reasons.push((reason, 1)),
            }
        }
        let text = reasons
            .into_iter()
            .map(|(reason, count)| tr!("%1 items: %2", count, reason))
            .collect::<Vec<_>>()
            .join(&tr!("; "));
        self.show_global_error(tr!("Tags were not changed on some items. %1", text));
        retagged
    }
}

/// 写完马上告诉搜索服务：侧栏的已知标签和搜索结果不用等它监听到变化后的静默和退避。服务没在
/// 跑就算了，监听或它起来时的全量检查迟早会看到。
fn report_changed_paths_command(paths: Vec<PathBuf>) -> Task<Message> {
    if paths.is_empty() {
        return Task::none();
    }
    Task::future(async move {
        if let Ok(socket_path) = file_search::default_socket_path() {
            let _ = file_search::report_changed_paths_via_socket(&socket_path, paths).await;
        }
    })
    .discard()
}

pub(crate) fn tag_editor_input_id() -> iced::widget::Id {
    iced::widget::Id::new("tag-editor-input")
}

fn read_selection_tags_command(
    targets: Vec<PathBuf>,
    message: impl FnOnce(Vec<PathBuf>, SelectionTags) -> TagMessage + Send + 'static,
) -> Task<Message> {
    Task::perform(
        async move {
            let read_targets = targets.clone();
            let tags = tokio::task::spawn_blocking(move || SelectionTags::read(&read_targets))
                .await
                .unwrap_or_default();
            (targets, tags)
        },
        move |(targets, tags)| Message::Tags(message(targets, tags)),
    )
}

fn write_tags_command(targets: Vec<PathBuf>, change: TagChange) -> Task<Message> {
    Task::perform(
        async move {
            tokio::task::spawn_blocking(move || file_core::change_tags(&targets, &change))
                .await
                .unwrap_or_default()
        },
        |report| Message::Tags(TagMessage::Written(Box::new(report))),
    )
}

pub(crate) fn tag_access_error_text(error: &TagAccessError) -> String {
    match error {
        TagAccessError::Unsupported => tr!("This location can't store tags"),
        TagAccessError::PermissionDenied => tr!("No permission to change the tags"),
        TagAccessError::TooLarge => tr!("Too many tags for this file system"),
        TagAccessError::Missing => tr!("The item no longer exists"),
        TagAccessError::Other(detail) => detail.clone(),
    }
}

pub(crate) fn tag_name_error_text(error: file_core::TagNameError) -> String {
    match error {
        file_core::TagNameError::Empty => tr!("Type a tag name"),
        file_core::TagNameError::ContainsComma => tr!("A tag name can't contain a comma"),
        file_core::TagNameError::ContainsControl => {
            tr!("A tag name can't contain line breaks or control characters")
        }
        file_core::TagNameError::TooLong => tr!("This tag name is too long"),
    }
}

#[cfg(test)]
#[path = "tags_tests.rs"]
mod tests;
