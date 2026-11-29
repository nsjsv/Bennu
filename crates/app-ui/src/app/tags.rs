//! 标签：右键菜单里的勾选、编辑标签对话框、写进文件和写完的提示、搜索服务推来的已知标签、
//! 侧栏点标签去搜索。标签本身只存在文件的扩展属性里（`file_core::tags`），这里不留副本：
//! 改完靠文件夹监视器换上新条目，不受监视的搜索结果按写完的报告换。

use std::collections::BTreeMap;
use std::path::PathBuf;

use file_core::{Tag, AttributeAccessError, TagChangeReport, TagColor, TagEdit, TagName};
use iced::Task;

use super::FileBrowser;
use crate::model::{ContextMenuState, Message};
use crate::tags::next_color;

#[derive(Debug, Clone)]
pub(crate) enum TagMessage {
    /// 打开右键菜单时对选中项读的标签。
    MenuTagsRead {
        targets: Vec<PathBuf>,
        tags: TargetTags,
    },
    /// 菜单里点了一个标签：选中的全都有就都去掉，否则都加上。
    MenuTagToggled(Tag),
    /// 打开编辑对话框（右键菜单「编辑标签…」、属性窗口「编辑…」、快捷键）。
    EditorRequested(Vec<PathBuf>),
    EditorTagsRead {
        targets: Vec<PathBuf>,
        tags: TargetTags,
    },
    EditorInputChanged(String),
    /// 输入框回车：加打的名字。
    EditorTagAdded(String),
    /// 点了一个补全：加这个已知标签，名字和颜色都是它的。
    EditorSuggestionChosen(Tag),
    EditorTagRemoved(Tag),
    /// 点了标签前（或输入框前）的圆点：展开或收起那一处的颜色。
    EditorColorsToggled(EditorColorTarget),
    EditorColorChosen(EditorColorTarget, TagColor),
    EditorConfirmed,
    Written(Box<TagChangeReport>),
    /// 搜索服务推来的已知标签（索引里出现过的全部标签）。
    KnownTagsChanged(Vec<Tag>),
    /// 侧栏点了一个标签：搜带这个标签（名字和颜色都对上）的文件和文件夹。
    SidebarTagOpened(Tag),
    /// 侧栏「标签」标题旁的箭头：展开或收起那排颜色。
    SidebarColorsToggled,
    /// 那排颜色里点了一个：只列这个颜色的标签；点已挑中的就回到全部。
    SidebarColorPicked(TagColor),
}

/// 侧栏「标签」一组标题旁箭头展开的那排颜色。收起就不再按颜色挑：列表少了一部分，却看不出
/// 在按哪个颜色筛，像是标签丢了。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum SidebarTagColors {
    #[default]
    Folded,
    Shown {
        only: Option<TagColor>,
    },
}

/// 侧栏这一组此刻画什么。
pub(crate) struct SidebarTagList<'a> {
    /// 展开时：用到的颜色（按固定顺序）和挑中的那个。收着时没有。
    pub(crate) color_row: Option<(Vec<TagColor>, Option<TagColor>)>,
    pub(crate) tags: Vec<&'a Tag>,
}

impl SidebarTagColors {
    pub(crate) fn list(self, known: &[Tag]) -> SidebarTagList<'_> {
        let Self::Shown { only } = self else {
            return SidebarTagList {
                color_row: None,
                tags: known.iter().collect(),
            };
        };
        let used = TagColor::ALL
            .into_iter()
            .filter(|color| known.iter().any(|tag| tag.color == *color))
            .collect::<Vec<_>>();
        // 挑中的颜色已经没有标签（标签没了）：当没挑，不留一个空列表。
        let only = only.filter(|color| used.contains(color));
        SidebarTagList {
            tags: known
                .iter()
                .filter(|tag| only.is_none_or(|color| tag.color == color))
                .collect(),
            color_row: Some((used, only)),
        }
    }
}

/// 一批条目各自的标签；读不了的（FAT U 盘、网络共享、没权限）只记个数。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct TargetTags {
    files: Vec<Vec<Tag>>,
    unavailable: usize,
}

impl TargetTags {
    /// 阻塞：每个文件两次 `getxattr`。
    pub(crate) fn read(paths: &[PathBuf]) -> Self {
        let mut read = Self::default();
        for path in paths {
            match file_core::read_tags(path) {
                Ok(tags) => read.files.push(tags),
                Err(_) => read.unavailable += 1,
            }
        }
        read
    }

    /// 按这串改动改完后，每个标签在几项上：和写文件同一个 `apply_tag_edits`，看到的就是写进去的。
    pub(crate) fn counted(&self, edits: &[TagEdit]) -> SelectionTags {
        let mut counts: BTreeMap<(String, TagColor), (Tag, usize)> = BTreeMap::new();
        for tags in &self.files {
            let mut tags = tags.clone();
            file_core::apply_tag_edits(&mut tags, edits);
            for tag in tags {
                counts.entry(tag.identity()).or_insert((tag, 0)).1 += 1;
            }
        }
        SelectionTags {
            items: self.files.len() + self.unavailable,
            counts: counts.into_values().collect(),
            unavailable: self.unavailable,
        }
    }
}

/// 一批条目上每个标签有几项。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SelectionTags {
    pub(crate) items: usize,
    /// 名字不分大小写、颜色相同的算一个，留第一次见到的写法。按名字、颜色排好。
    pub(crate) counts: Vec<(Tag, usize)>,
    /// 存不了或读不了标签的有几项。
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
    pub(crate) fn presence(&self, tag: &Tag) -> TagPresence {
        let identity = tag.identity();
        match self
            .counts
            .iter()
            .find(|(known, _)| known.identity() == identity)
        {
            Some((_, count)) => self.presence_of_count(*count),
            None => TagPresence::None,
        }
    }

    fn presence_of_count(&self, count: usize) -> TagPresence {
        if count == self.items {
            TagPresence::All
        } else {
            TagPresence::Some
        }
    }

    /// 一项都存不了标签：菜单里那一组灰掉写明原因。
    pub(crate) fn none_can_hold_tags(&self) -> bool {
        self.items > 0 && self.unavailable == self.items
    }

    pub(crate) fn tags(&self) -> impl Iterator<Item = &Tag> {
        self.counts.iter().map(|(tag, _)| tag)
    }

    /// 对话框一行一个：标签和它在全部还是部分项上。
    pub(crate) fn rows(&self) -> impl Iterator<Item = (&Tag, TagPresence)> {
        self.counts
            .iter()
            .map(|(tag, count)| (tag, self.presence_of_count(*count)))
    }
}

/// 点一下标签行的效果：全都有就都去掉，否则（没有、部分有）都加上。
pub(crate) fn toggle_edit(selection: &SelectionTags, tag: &Tag) -> TagEdit {
    match selection.presence(tag) {
        TagPresence::All => TagEdit::Remove(tag.clone()),
        TagPresence::Some | TagPresence::None => TagEdit::Add(tag.clone()),
    }
}

/// 右键菜单这一批的标签：打开菜单那一刻的选中项和已知标签，选中项的标签读到前是 None。
#[derive(Debug, Clone, Default)]
pub(crate) struct MenuTags {
    pub(crate) targets: Vec<PathBuf>,
    pub(crate) read: Option<SelectionTags>,
    pub(crate) known: Vec<Tag>,
}

/// 编辑对话框里给哪一处挑颜色：列表里已有的一个标签，或输入框里正要加的那个。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EditorColorTarget {
    Tag(Tag),
    Typed,
}

/// 编辑标签对话框。改动按做的顺序记着，「完成」时一次写进全部文件。
#[derive(Debug, Clone)]
pub(crate) struct TagEditorState {
    pub(crate) targets: Vec<PathBuf>,
    /// 打开时读到的；读到前是 None。
    pub(crate) original: Option<TargetTags>,
    edits: Vec<TagEdit>,
    pub(crate) input: String,
    pub(crate) input_error: Option<String>,
    pub(crate) colors_open: Option<EditorColorTarget>,
    /// 给正要加的标签挑的颜色；没挑时按 `automatic_color` 定。加上后清掉。
    pub(crate) typed_color: Option<TagColor>,
    pub(crate) known: Vec<Tag>,
}

impl TagEditorState {
    fn new(targets: Vec<PathBuf>, known: Vec<Tag>) -> Self {
        Self {
            targets,
            original: None,
            edits: Vec::new(),
            input: String::new(),
            input_error: None,
            colors_open: None,
            typed_color: None,
            known,
        }
    }

    /// 现在的样子：读到的标签按这次的改动改过。读到前是 None。
    pub(crate) fn shown(&self) -> Option<SelectionTags> {
        self.original
            .as_ref()
            .map(|original| original.counted(&self.edits))
    }

    /// 输入框下面的补全：已知标签里名字以输入开头（不分大小写）、还没在列表里的，最多几个。
    pub(crate) fn suggestions(&self) -> Vec<&Tag> {
        let typed = file_core::tag_key(self.input.trim());
        if typed.is_empty() {
            return Vec::new();
        }
        let shown = self.shown().unwrap_or_default();
        self.known
            .iter()
            .filter(|tag| tag.name.key().starts_with(&typed))
            .filter(|tag| shown.presence(tag) == TagPresence::None)
            .take(EDITOR_SUGGESTION_LIMIT)
            .collect()
    }

    /// 回车、点「完成」时框里还有字，都经这里加。名字不行就留在框里报错，返回 false。
    fn add_typed(&mut self, input: &str) -> bool {
        match TagName::parse(input) {
            Ok(name) => {
                let color = self
                    .typed_color
                    .unwrap_or_else(|| self.automatic_color(&name));
                self.add(Tag { name, color });
                true
            }
            Err(error) => {
                self.input_error = Some(tag_name_error_text(error));
                false
            }
        }
    }

    fn add(&mut self, tag: Tag) {
        self.edits.push(TagEdit::Add(tag));
        self.input.clear();
        self.input_error = None;
        self.typed_color = None;
        self.colors_open = None;
    }

    /// 已知标签加上这几项上现在的（包括刚加的）：新标签的颜色照着它们挑。
    fn tags_in_use(&self) -> Vec<Tag> {
        let mut tags = self.known.clone();
        if let Some(shown) = self.shown() {
            tags.extend(shown.tags().cloned());
        }
        tags
    }

    /// 没挑颜色时：这个名字已有、而且只有一种颜色，就用它（加上就是同一个标签）；否则分一个
    /// 还没人用的。
    fn automatic_color(&self, name: &TagName) -> TagColor {
        let in_use = self.tags_in_use();
        let key = name.key();
        let mut colors = in_use
            .iter()
            .filter(|tag| tag.name.key() == key)
            .map(|tag| tag.color)
            .collect::<Vec<_>>();
        colors.sort();
        colors.dedup();
        match colors.as_slice() {
            [only] => *only,
            _ => next_color(&in_use),
        }
    }

    /// 输入框前圆点的颜色，就是回车或「完成」时这个标签会有的颜色。
    pub(crate) fn typed_tag_color(&self) -> TagColor {
        self.typed_color
            .unwrap_or_else(|| match TagName::parse(&self.input) {
                Ok(name) => self.automatic_color(&name),
                Err(_) => next_color(&self.tags_in_use()),
            })
    }

    pub(crate) fn colors_open_at(&self, target: &EditorColorTarget) -> bool {
        self.colors_open.as_ref() == Some(target)
    }

    /// 列表里一行换颜色：只换这几项里带着它的，没带的不会多出这个标签。
    fn recolor(&mut self, tag: Tag, color: TagColor) {
        if tag.color != color {
            self.edits.push(TagEdit::Recolor(tag, color));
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
                        menu.tags.read = Some(tags.counted(&[]));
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
                let edit = toggle_edit(read, &tag);
                write_tags_command(menu.tags.targets.clone(), vec![edit])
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
                    editor.add_typed(&input);
                }
                Task::none()
            }
            TagMessage::EditorSuggestionChosen(tag) => {
                if let Some(editor) = &mut self.tag_editor {
                    editor.add(tag);
                }
                Task::none()
            }
            TagMessage::EditorTagRemoved(tag) => {
                if let Some(editor) = &mut self.tag_editor {
                    editor.edits.push(TagEdit::Remove(tag));
                }
                Task::none()
            }
            TagMessage::EditorColorsToggled(target) => {
                if let Some(editor) = &mut self.tag_editor {
                    editor.colors_open = (!editor.colors_open_at(&target)).then_some(target);
                }
                Task::none()
            }
            TagMessage::EditorColorChosen(target, color) => {
                if let Some(editor) = &mut self.tag_editor {
                    match target {
                        EditorColorTarget::Tag(tag) => editor.recolor(tag, color),
                        EditorColorTarget::Typed => editor.typed_color = Some(color),
                    }
                    editor.colors_open = None;
                }
                Task::none()
            }
            TagMessage::EditorConfirmed => {
                let Some(mut editor) = self.tag_editor.take() else {
                    return Task::none();
                };
                // 框里打了字没回车也算加上（输入法的回车常只是上屏）；名字不行就不关，让人看到报错。
                let typed = editor.input.clone();
                if !typed.trim().is_empty() && !editor.add_typed(&typed) {
                    self.tag_editor = Some(editor);
                    return Task::none();
                }
                if editor.edits.is_empty() {
                    return Task::none();
                }
                write_tags_command(editor.targets, editor.edits)
            }
            TagMessage::Written(report) => self.accept_tags_written(*report),
            TagMessage::KnownTagsChanged(tags) => {
                self.known_tags = tags;
                Task::none()
            }
            TagMessage::SidebarTagOpened(tag) => {
                self.context_menu = None;
                let filters = crate::model::SearchFilterPresetState {
                    required_tags: vec![file_search::TagFilter {
                        name: tag.name.as_str().to_owned(),
                        color: Some(tag.color),
                    }],
                    ..Default::default()
                };
                self.open_search_with(String::new(), filters)
            }
            TagMessage::SidebarColorsToggled => {
                self.sidebar_tag_colors = match self.sidebar_tag_colors {
                    SidebarTagColors::Folded => SidebarTagColors::Shown { only: None },
                    SidebarTagColors::Shown { .. } => SidebarTagColors::Folded,
                };
                Task::none()
            }
            TagMessage::SidebarColorPicked(color) => {
                if let SidebarTagColors::Shown { only } = &mut self.sidebar_tag_colors {
                    *only = (*only != Some(color)).then_some(color);
                }
                Task::none()
            }
        }
    }

    /// 右键菜单打开时：记下这一刻的选中项、已知标签，起一次读（选中项各有哪些标签），
    /// 读到了子菜单才列出勾。
    pub(super) fn read_menu_tags(&mut self) -> Task<Message> {
        let targets = self.selected_paths_for_operation();
        let known = self.known_tags.clone();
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
        self.tag_editor = Some(TagEditorState::new(
            targets.clone(),
            self.known_tags.clone(),
        ));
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
    message: impl FnOnce(Vec<PathBuf>, TargetTags) -> TagMessage + Send + 'static,
) -> Task<Message> {
    Task::perform(
        async move {
            let read_targets = targets.clone();
            let tags = tokio::task::spawn_blocking(move || TargetTags::read(&read_targets))
                .await
                .unwrap_or_default();
            (targets, tags)
        },
        move |(targets, tags)| Message::Tags(message(targets, tags)),
    )
}

fn write_tags_command(targets: Vec<PathBuf>, edits: Vec<TagEdit>) -> Task<Message> {
    Task::perform(
        async move {
            tokio::task::spawn_blocking(move || file_core::change_tags(&targets, &edits))
                .await
                .unwrap_or_default()
        },
        |report| Message::Tags(TagMessage::Written(Box::new(report))),
    )
}

pub(crate) fn tag_access_error_text(error: &AttributeAccessError) -> String {
    match error {
        AttributeAccessError::Unsupported => tr!("This location can't store tags"),
        AttributeAccessError::PermissionDenied => tr!("No permission to change the tags"),
        AttributeAccessError::TooLarge => tr!("Too many tags for this file system"),
        AttributeAccessError::Missing => tr!("The item no longer exists"),
        AttributeAccessError::Other(detail) => detail.clone(),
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
