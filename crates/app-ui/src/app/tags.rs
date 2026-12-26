//! 标签：右键菜单里的勾选、编辑标签对话框、写进文件和写完的提示、搜索服务推来的已知标签、
//! 侧栏点标签去搜索。标签本身只存在文件的扩展属性里（`file_core::tags`），这里不留副本：
//! 改完靠文件夹监视器换上新条目，不受监视的搜索结果按写完的报告换。

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;

use bennu_sidebar::{tag_tree_rows, TagTreeRow};
use file_core::{AttributeAccessError, Tag, TagChangeReport, TagColor, TagEdit, TagName};
use file_search::TagFilter;
use crate::task::{Task, UiTask};

pub(crate) use file_search::find_query::tag_name_error_text;

use super::FileBrowser;
use crate::model::Message;
use crate::tags::next_color;
use crate::ui_request::UiRequest;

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
    /// 打开编辑对话框：选中的那些（右键菜单「编辑标签…」、快捷键），或者属性窗口看着的那些。
    SelectionEditorRequested,
    EditorRequested(Arc<[PathBuf]>),
    EditorTagsRead {
        targets: Arc<[PathBuf]>,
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
    /// 侧栏点了一行：搜带着这一支标签的文件和文件夹。按着 Ctrl 时加进当前搜索（都要有），已在里面就去掉。
    SidebarTagOpened(TagFilter),
    /// 侧栏一行右边的箭头：展开或收起它的下层（`TagTreeRow::key`）。
    SidebarTagFoldToggled(String),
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

/// 侧栏「标签」一组：那排颜色，和树里展开着的行（`TagTreeRow::key`）。都不存进设置，有下层的默认收着。
#[derive(Debug, Clone, Default)]
pub(crate) struct SidebarTags {
    pub(crate) colors: SidebarTagColors,
    unfolded: BTreeSet<String>,
}

/// 侧栏这一组此刻画什么。
pub(crate) struct SidebarTagList {
    /// 展开时：用到的颜色（按固定顺序）和挑中的那个。收着时没有。
    pub(crate) color_row: Option<(Vec<TagColor>, Option<TagColor>)>,
    pub(crate) rows: Vec<TagTreeRow>,
    only: Option<TagColor>,
}

impl SidebarTagList {
    /// 点这一行找什么：这一支；挑了颜色就只要这个颜色的，和树里列出来的一样。
    pub(crate) fn filter(&self, row: &TagTreeRow) -> TagFilter {
        TagFilter {
            name: row.scope.clone(),
            color: self.only,
        }
    }
}

impl SidebarTags {
    pub(crate) fn list(&self, known: &[Tag]) -> SidebarTagList {
        let SidebarTagColors::Shown { only } = self.colors else {
            return SidebarTagList {
                color_row: None,
                rows: tag_tree_rows(known, None, &self.unfolded),
                only: None,
            };
        };
        let used = TagColor::ALL
            .into_iter()
            .filter(|color| known.iter().any(|tag| tag.color == *color))
            .collect::<Vec<_>>();
        // 挑中的颜色已经没有标签（标签没了）：当没挑，不留一个空列表。
        let only = only.filter(|color| used.contains(color));
        SidebarTagList {
            color_row: Some((used, only)),
            rows: tag_tree_rows(known, only, &self.unfolded),
            only,
        }
    }

    fn toggle_fold(&mut self, key: String) {
        if !self.unfolded.remove(&key) {
            self.unfolded.insert(key);
        }
    }
}

/// 一批条目各自的标签，标得一样的只记一份和有几个（全选几万个时多半都没标签）；读不了的（FAT U 盘、网络共享、
/// 没权限）只记个数。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct TargetTags {
    /// 按第一次见到的先后。
    files: Vec<(Vec<Tag>, usize)>,
    unavailable: usize,
}

impl TargetTags {
    /// 阻塞：每个文件两次 `getxattr`。
    pub(crate) fn read(paths: &[PathBuf]) -> Self {
        let read: Vec<_> = paths
            .iter()
            .map(|path| file_core::read_tags(path))
            .collect();
        let unavailable = read.iter().filter(|tags| tags.is_err()).count();
        Self::grouped(read.into_iter().flatten(), unavailable)
    }

    fn grouped(files: impl Iterator<Item = Vec<Tag>>, unavailable: usize) -> Self {
        let mut grouped: Vec<(Vec<Tag>, usize)> = Vec::new();
        let mut places = HashMap::new();
        for tags in files {
            let place = *places.entry(tags).or_insert_with_key(|tags| {
                grouped.push((tags.clone(), 0));
                grouped.len() - 1
            });
            grouped[place].1 += 1;
        }
        Self {
            files: grouped,
            unavailable,
        }
    }

    /// 按这串改动改完后，每个标签在几项上：和写文件同一个 `apply_tag_edits`，看到的就是写进去的。
    pub(crate) fn counted(&self, edits: &[TagEdit]) -> SelectionTags {
        let mut counts: BTreeMap<(String, TagColor), (Tag, usize)> = BTreeMap::new();
        for (tags, files) in &self.files {
            let mut tags = tags.clone();
            file_core::apply_tag_edits(&mut tags, edits);
            for tag in tags {
                counts.entry(tag.identity()).or_insert((tag, 0)).1 += files;
            }
        }
        let readable: usize = self.files.iter().map(|(_, files)| files).sum();
        SelectionTags {
            items: readable + self.unavailable,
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

/// 一批条目读到的标签和这次的改动（按做的顺序）。现在的样子在读到、改动时算好一次，画的时候直接用：
/// 算一遍要把每个条目的标签都过一遍，选中十万个时每帧都算会卡。
#[derive(Debug, Clone, Default)]
pub(crate) struct EditedTags {
    original: Option<TargetTags>,
    edits: Vec<TagEdit>,
    shown: Option<SelectionTags>,
}

impl EditedTags {
    /// 现在的样子：读到的按这次的改动改过（和写文件同一个 `apply_tag_edits`）。读到前是 None。
    pub(crate) fn shown(&self) -> Option<&SelectionTags> {
        self.shown.as_ref()
    }

    fn accept_read(&mut self, original: TargetTags) {
        self.shown = Some(original.counted(&self.edits));
        self.original = Some(original);
    }

    fn push(&mut self, edit: TagEdit) {
        self.edits.push(edit);
        self.shown = self
            .original
            .as_ref()
            .map(|original| original.counted(&self.edits));
    }
}

/// 右键菜单这一批的标签：打开菜单那一刻的选中项和已知标签，读到的标签和菜单开着时点过的改动。
/// 菜单点了不关，可以连着勾几个；每点一下就写（`TagWrites` 按顺序写），勾、横杠按改过的样子画。
#[derive(Debug, Clone, Default)]
pub(crate) struct MenuTags {
    /// 第几次打开菜单：上一次的读完了不算这一次的。
    opening: u64,
    /// 和标签一起读到，读到前是空的。
    targets: Arc<[PathBuf]>,
    known: Vec<Tag>,
    edited: EditedTags,
    /// 子菜单列哪些、什么顺序：读到时定下，之后勾来勾去不变，行不会在鼠标底下跳。
    listed: Vec<Tag>,
}

impl MenuTags {
    /// 读到前是 None。
    pub(crate) fn shown(&self) -> Option<&SelectionTags> {
        self.edited.shown()
    }

    /// 选中项已有的在前，再按名字补已知的，最多 `MENU_TAG_LIMIT` 个。读到前是空的。
    pub(crate) fn listed(&self) -> &[Tag] {
        &self.listed
    }

    /// 菜单里的改动都在读到之后（点之前要先有勾），读到时看到的就是选中项本来的标签。
    fn accept_read(&mut self, original: TargetTags) {
        self.edited.accept_read(original);
        let Some(own) = self.edited.shown() else {
            return;
        };
        self.listed = own
            .tags()
            .chain(
                self.known
                    .iter()
                    .filter(|known| own.presence(known) == TagPresence::None),
            )
            .take(MENU_TAG_LIMIT)
            .cloned()
            .collect();
    }
}

/// 标签按做的顺序一批一批写：同一个文件上两批同时读、改、写，后写完的会冲掉先写的（菜单里连点两下、
/// 菜单那批还没写完就在对话框点了「完成」）。
#[derive(Debug, Default)]
pub(crate) struct TagWrites {
    writing: bool,
    waiting: VecDeque<(Arc<[PathBuf]>, Vec<TagEdit>)>,
}

impl TagWrites {
    fn write(&mut self, targets: Arc<[PathBuf]>, edits: Vec<TagEdit>) -> Task<Message> {
        if self.writing {
            self.waiting.push_back((targets, edits));
            return Task::none();
        }
        self.writing = true;
        write_tags_command(targets, edits)
    }

    /// 一批写完：起下一批。
    fn written(&mut self) -> Task<Message> {
        match self.waiting.pop_front() {
            Some((targets, edits)) => write_tags_command(targets, edits),
            None => {
                self.writing = false;
                Task::none()
            }
        }
    }
}

/// 编辑对话框里给哪一处挑颜色：列表里已有的一个标签，或输入框里正要加的那个。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum EditorColorTarget {
    Tag(Tag),
    Typed,
}

/// 编辑标签对话框。改动按做的顺序记着，「完成」时一次写进全部文件。
#[derive(Debug, Clone)]
pub(crate) struct TagEditorState {
    pub(crate) targets: Arc<[PathBuf]>,
    /// 打开时读到的和这次的改动；还没读到时也能先加。
    edited: EditedTags,
    pub(crate) input: String,
    pub(crate) input_error: Option<String>,
    pub(crate) colors_open: Option<EditorColorTarget>,
    /// 给正要加的标签挑的颜色；没挑时按 `automatic_color` 定。加上后清掉。
    pub(crate) typed_color: Option<TagColor>,
    pub(crate) known: Vec<Tag>,
}

impl TagEditorState {
    fn new(targets: Arc<[PathBuf]>, known: Vec<Tag>) -> Self {
        Self {
            targets,
            edited: EditedTags::default(),
            input: String::new(),
            input_error: None,
            colors_open: None,
            typed_color: None,
            known,
        }
    }

    /// 现在的样子：读到的标签按这次的改动改过。读到前是 None。
    pub(crate) fn shown(&self) -> Option<&SelectionTags> {
        self.edited.shown()
    }

    /// 输入框下面的补全：已知标签里名字或其中一层以输入开头（不分大小写；打「发票」也提示「工作/发票」）、
    /// 还没在列表里的，最多几个。
    pub(crate) fn suggestions(&self) -> Vec<&Tag> {
        let typed = file_core::tag_key(self.input.trim());
        if typed.is_empty() {
            return Vec::new();
        }
        let shown = self.shown();
        self.known
            .iter()
            .filter(|tag| {
                let key = tag.name.key();
                key.starts_with(&typed)
                    || file_core::tag_levels(&key).any(|(_, level)| level.starts_with(&typed))
            })
            .filter(|tag| shown.is_none_or(|shown| shown.presence(tag) == TagPresence::None))
            .take(EDITOR_SUGGESTION_LIMIT)
            .collect()
    }

    /// 框里的字变了。逗号（`,` `，`）前的每一段马上加成标签，框里只留最后一段：粘贴「工作,发票」一次
    /// 加两个。一段名字不行就停在那里，框里留着从这段起的原文，报这段的错。
    fn type_input(&mut self, input: String) {
        self.input_error = None;
        let mut rest = input.as_str();
        while let Some((typed, after)) = rest.split_once([',', '，']) {
            if !typed.trim().is_empty() && !self.add_typed(typed) {
                break;
            }
            rest = after;
        }
        self.input = rest.to_owned();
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
        self.edited.push(TagEdit::Add(tag));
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
            self.edited.push(TagEdit::Recolor(tag, color));
        }
    }
}

const EDITOR_SUGGESTION_LIMIT: usize = 6;

/// 子菜单里最多列这么多个标签；再多的在编辑对话框里。
pub(crate) const MENU_TAG_LIMIT: usize = 12;

impl FileBrowser {
    pub(super) fn handle_tag_message(&mut self, message: TagMessage) -> Task<Message> {
        match message {
            TagMessage::MenuTagsRead {
                opening,
                targets,
                tags,
            } => {
                if self.menu_tags.opening == opening {
                    self.menu_tags.targets = targets;
                    self.menu_tags.accept_read(tags);
                }
                Task::none()
            }
            TagMessage::MenuTagToggled(tag) => {
                let shown = self.menu_tags.shown().expect("菜单里列出了标签就是读到了");
                let edit = toggle_edit(shown, &tag);
                self.menu_tags.edited.push(edit.clone());
                let targets = self.menu_tags.targets.clone();
                self.tag_writes.write(targets, vec![edit])
            }
            TagMessage::SelectionEditorRequested => {
                let targets = self.operation_targets();
                Task::perform(async move { targets.paths().into() }, |targets| {
                    Message::Tags(TagMessage::EditorRequested(targets))
                })
            }
            TagMessage::EditorRequested(targets) => self.open_tag_editor(targets),
            TagMessage::EditorTagsRead { targets, tags } => {
                if let Some(editor) = &mut self.tag_editor {
                    if editor.targets == targets {
                        editor.edited.accept_read(tags);
                    }
                }
                Task::none()
            }
            TagMessage::EditorInputChanged(input) => {
                if let Some(editor) = &mut self.tag_editor {
                    editor.type_input(input);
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
                    editor.edited.push(TagEdit::Remove(tag));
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
                if editor.edited.edits.is_empty() {
                    return Task::none();
                }
                self.tag_writes.write(editor.targets, editor.edited.edits)
            }
            TagMessage::Written(report) => {
                let next = self.tag_writes.written();
                Task::batch([self.accept_tags_written(*report), next])
            }
            TagMessage::KnownTagsChanged(tags) => {
                self.known_tags = tags;
                Task::none()
            }
            TagMessage::SidebarTagOpened(filter) => {
                if self.keyboard_modifiers.control() && self.active_search().is_some() {
                    return self.toggle_search_tag(filter);
                }
                let filters = crate::model::SearchFilterPresetState {
                    required_tags: vec![filter],
                    ..Default::default()
                };
                self.open_search_with(String::new(), filters)
            }
            TagMessage::SidebarTagFoldToggled(key) => {
                self.sidebar_tags.toggle_fold(key);
                Task::none()
            }
            TagMessage::SidebarColorsToggled => {
                self.sidebar_tags.colors = match self.sidebar_tags.colors {
                    SidebarTagColors::Folded => SidebarTagColors::Shown { only: None },
                    SidebarTagColors::Shown { .. } => SidebarTagColors::Folded,
                };
                Task::none()
            }
            TagMessage::SidebarColorPicked(color) => {
                if let SidebarTagColors::Shown { only } = &mut self.sidebar_tags.colors {
                    *only = (*only != Some(color)).then_some(color);
                }
                Task::none()
            }
        }
    }

    /// 右键菜单打开时：记下这一刻的选中项、已知标签，起一次读（选中项各有哪些标签），
    /// 读到了子菜单才列出勾。
    pub(super) fn read_menu_tags(&mut self) -> Task<Message> {
        let chosen = self.operation_targets();
        let opening = self.menu_tags.opening + 1;
        self.menu_tags = MenuTags {
            opening,
            known: self.known_tags.clone(),
            ..MenuTags::default()
        };
        if chosen.is_empty() {
            return Task::none();
        }
        // 全选几万个时路径也在后台拿出来：在这里拿菜单要等它。
        let read = tokio::task::spawn_blocking(move || {
            let targets: Arc<[PathBuf]> = chosen.paths().into();
            let tags = TargetTags::read(&targets);
            (targets, tags)
        });
        Task::perform(read, move |read| {
            let (targets, tags) = read.expect("读标签的线程不会崩");
            Message::Tags(TagMessage::MenuTagsRead {
                opening,
                targets,
                tags,
            })
        })
    }

    pub(super) fn open_tag_editor(&mut self, targets: Arc<[PathBuf]>) -> Task<Message> {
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
            // 从属性窗口打开时对话框在主窗口里，把主窗口叫到前面。
            Task::ui(UiRequest::FocusMainWindow { token: None }),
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

fn read_selection_tags_command(
    targets: Arc<[PathBuf]>,
    message: impl FnOnce(Arc<[PathBuf]>, TargetTags) -> TagMessage + Send + 'static,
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

fn write_tags_command(targets: Arc<[PathBuf]>, edits: Vec<TagEdit>) -> Task<Message> {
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

#[cfg(test)]
#[path = "tags_tests.rs"]
mod tests;
