//! 「标签…」小浮窗：上面是选中的几样现在有的标签，一个框打字就找，下面列着能点的，没有叫这个名字的就能新建。点一下马上
//! 写进文件，没有「完成」。

use std::path::PathBuf;
use std::sync::Arc;

use bennu_ui_types::keyboard::{self, key::Named};
use file_core::{Tag, TagColor, TagEdit, TagName};

use super::selection::{EditedTags, SelectionTags, TargetTags};
use super::{tag_name_error_text, FileBrowser, TagMessage};
use crate::model::Message;
use crate::tags::next_color;
use crate::task::{Task, UiTask};
use crate::ui_request::UiRequest;

#[derive(Debug, Clone)]
pub(crate) enum TagEditorMessage {
    InputChanged(String),
    /// 上下键：高亮下一行、上一行。
    HighlightMoved {
        down: bool,
    },
    /// 回车：和点高亮的那一行一样。
    HighlightedPressed,
    RowPressed(TagEditorRow),
    TagRemoved(Tag),
    /// 给要新建的那个挑颜色。
    ColorPicked(TagColor),
}

/// 列着的一行。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum TagEditorRow {
    Known(Tag),
    /// 还没有叫这个名字（或者挑了别的颜色）的：新建一个，给选中的都加上。
    New(Tag),
}

#[derive(Debug, Clone)]
pub(crate) struct TagEditorState {
    pub(crate) targets: Arc<[PathBuf]>,
    edited: EditedTags,
    pub(crate) input: String,
    pub(crate) input_error: Option<String>,
    /// 给要新建的挑的颜色；没挑时分一个还没人用的。建好后清掉。
    picked_color: Option<TagColor>,
    rows: Vec<TagEditorRow>,
    pub(crate) highlighted: usize,
}

impl TagEditorState {
    pub(super) fn new(targets: Arc<[PathBuf]>, all: &[Tag]) -> Self {
        let mut editor = Self {
            targets,
            edited: EditedTags::default(),
            input: String::new(),
            input_error: None,
            picked_color: None,
            rows: Vec::new(),
            highlighted: 0,
        };
        editor.relist(all);
        editor
    }

    /// 选中的几样现在有哪些标签。读到前是 None。
    pub(crate) fn shown(&self) -> Option<&SelectionTags> {
        self.edited.shown()
    }

    pub(crate) fn rows(&self) -> &[TagEditorRow] {
        &self.rows
    }

    /// 没打字时列全部；打了字的列名字里有它的：正好叫这个的最前，有一层以它开头的其次。
    pub(super) fn relist(&mut self, all: &[Tag]) {
        let typed = file_core::tag_key(self.input.trim());
        let mut found: Vec<(u8, &Tag)> = all
            .iter()
            .filter_map(|tag| {
                let key = tag.name.key();
                let starts = |text: &str| text.starts_with(&typed);
                let rank = match key.find(&typed)? {
                    0 if key == typed => 0,
                    0 => 1,
                    _ if file_core::tag_levels(&key).any(|(_, level)| starts(level)) => 1,
                    _ => 2,
                };
                Some((rank, tag))
            })
            .collect();
        // 稳定的排序：同样匹配的照侧栏的先后。
        found.sort_by_key(|(rank, _)| *rank);
        self.rows = found
            .into_iter()
            .map(|(_, tag)| TagEditorRow::Known(tag.clone()))
            .collect();
        let new = TagName::parse(&self.input)
            .ok()
            .and_then(|name| self.new_tag(name, all));
        // 正好叫这个名字的已经有了，还挑了别的颜色：新建的那个就是要的，排在前面。
        match (new, self.picked_color) {
            (Some(tag), Some(_)) => self.rows.insert(0, TagEditorRow::New(tag)),
            (Some(tag), None) => self.rows.push(TagEditorRow::New(tag)),
            (None, _) => {}
        }
        self.highlighted = self.highlighted.min(self.rows.len().saturating_sub(1));
    }

    /// 叫 `name` 的还没有，或者挑的颜色还没有：能新建的那一个。
    fn new_tag(&self, name: TagName, all: &[Tag]) -> Option<Tag> {
        let key = name.key();
        let mut colors = all
            .iter()
            .filter(|tag| tag.name.key() == key)
            .map(|tag| tag.color)
            .peekable();
        match (self.picked_color, colors.peek()) {
            (None, Some(_)) => None,
            (None, None) => Some(Tag {
                name,
                color: next_color(all),
            }),
            (Some(color), _) => {
                (!colors.any(|known| known == color)).then_some(Tag { name, color })
            }
        }
    }

    /// 要新建的那个的颜色；没有能新建的是 `None`。
    pub(crate) fn new_color(&self) -> Option<TagColor> {
        self.rows.iter().find_map(|row| match row {
            TagEditorRow::New(tag) => Some(tag.color),
            TagEditorRow::Known(_) => None,
        })
    }

    /// 框里的字变了。逗号（`,` `，`）前的每一段马上加上，框里只留最后一段：粘贴「工作,发票」一次加两个。一段名字不行
    /// 就停在那里，框里留着从这段起的原文，报这段的错。返回要加的名字。
    fn type_input(&mut self, input: String) -> Vec<TagName> {
        self.input_error = None;
        self.highlighted = 0;
        let mut names = Vec::new();
        let mut rest = input.as_str();
        while let Some((typed, after)) = rest.split_once([',', '，']) {
            if !typed.trim().is_empty() {
                match TagName::parse(typed) {
                    Ok(name) => names.push(name),
                    Err(error) => {
                        self.input_error = Some(tag_name_error_text(error));
                        break;
                    }
                }
            }
            rest = after;
        }
        self.input = rest.to_owned();
        names
    }

    fn move_highlight(&mut self, down: bool) {
        let count = self.rows.len();
        if count > 0 {
            let step = if down { 1 } else { count - 1 };
            self.highlighted = (self.highlighted + step) % count;
        }
    }

    fn clear_input(&mut self) {
        self.input.clear();
        self.input_error = None;
        self.picked_color = None;
        self.highlighted = 0;
    }
}

impl FileBrowser {
    pub(in crate::app) fn open_tag_editor(&mut self, targets: Arc<[PathBuf]>) -> Task<Message> {
        if targets.is_empty() {
            return Task::none();
        }
        self.tag_editor = Some(TagEditorState::new(targets.clone(), &self.all_tags));
        Task::batch([
            read_editor_tags_command(targets),
            // 从属性窗口打开时浮窗在主窗口里，把主窗口叫到前面。
            Task::ui(UiRequest::FocusMainWindow { token: None }),
        ])
    }

    /// 没改成的那几个还是原来的样子：重读一遍，浮窗里不留着假的勾。
    pub(super) fn reread_editor_tags(&mut self) -> Task<Message> {
        let Some(editor) = &mut self.tag_editor else {
            return Task::none();
        };
        editor.edited = EditedTags::default();
        read_editor_tags_command(editor.targets.clone())
    }

    pub(super) fn accept_editor_tags(
        &mut self,
        targets: Arc<[PathBuf]>,
        tags: TargetTags,
    ) -> Task<Message> {
        let editor = self.tag_editor.as_mut();
        let Some(editor) = editor.filter(|editor| editor.targets == targets) else {
            return Task::none();
        };
        let edits = editor.edited.accept_read(tags);
        self.edit_tags(targets, edits)
    }

    /// 浮窗的输入框不用的键：上下键挪高亮。别的不管，也到不了文件区（浮窗开着时那里的键都不响）。
    pub(in crate::app) fn tag_editor_key(&mut self, key: &keyboard::Key) -> Option<Task<Message>> {
        self.tag_editor.as_ref()?;
        let down = match key.as_ref() {
            keyboard::Key::Named(Named::ArrowDown) => true,
            keyboard::Key::Named(Named::ArrowUp) => false,
            _ => return None,
        };
        Some(self.handle_tag_editor_message(TagEditorMessage::HighlightMoved { down }))
    }

    pub(super) fn handle_tag_editor_message(&mut self, message: TagEditorMessage) -> Task<Message> {
        let Some(editor) = &mut self.tag_editor else {
            return Task::none();
        };
        match message {
            TagEditorMessage::InputChanged(input) => {
                let names = editor.type_input(input);
                let added = names
                    .into_iter()
                    .map(|name| self.add_named_tag(name))
                    .collect::<Vec<_>>();
                self.relist_editor();
                Task::batch(added)
            }
            TagEditorMessage::HighlightMoved { down } => {
                editor.move_highlight(down);
                Task::none()
            }
            TagEditorMessage::HighlightedPressed => {
                match editor.rows.get(editor.highlighted).cloned() {
                    Some(row) => self.press_editor_row(row),
                    // 名字不行，没有能点的：说为什么。
                    None => {
                        let named = TagName::parse(&editor.input);
                        editor.input_error = named.err().map(tag_name_error_text);
                        Task::none()
                    }
                }
            }
            TagEditorMessage::RowPressed(row) => self.press_editor_row(row),
            TagEditorMessage::TagRemoved(tag) => self.edit_editor_tags(TagEdit::Remove(tag)),
            TagEditorMessage::ColorPicked(color) => {
                editor.picked_color = Some(color);
                editor.highlighted = 0;
                self.relist_editor();
                Task::none()
            }
        }
    }

    /// 点了一行：已有的加上、去掉，新的建好再加上。打的字用完了，清掉接着打下一个。
    fn press_editor_row(&mut self, row: TagEditorRow) -> Task<Message> {
        let editor = self.tag_editor.as_mut().expect("开着才点得到");
        editor.clear_input();
        let pressed = match row {
            TagEditorRow::Known(tag) => {
                let targets = editor.targets.clone();
                let edit = editor.edited.toggle(tag);
                self.edit_tags(targets, edit.into_iter().collect())
            }
            TagEditorRow::New(tag) => Task::batch([
                self.keep_new_tag(tag.clone()),
                self.edit_editor_tags(TagEdit::Add(tag)),
            ]),
        };
        self.relist_editor();
        pressed
    }

    /// 加上叫 `name` 的：已有的用已有的（几种颜色时第一种），没有的新建。
    fn add_named_tag(&mut self, name: TagName) -> Task<Message> {
        let key = name.key();
        let known = self.all_tags.iter().find(|tag| tag.name.key() == key);
        if let Some(tag) = known.cloned() {
            return self.edit_editor_tags(TagEdit::Add(tag));
        }
        let color = next_color(&self.all_tags);
        let tag = Tag { name, color };
        Task::batch([
            self.keep_new_tag(tag.clone()),
            self.edit_editor_tags(TagEdit::Add(tag)),
        ])
    }

    fn edit_editor_tags(&mut self, edit: TagEdit) -> Task<Message> {
        let editor = self.tag_editor.as_mut().expect("开着才改得到");
        editor.edited.push(edit.clone());
        let targets = editor.targets.clone();
        self.edit_tags(targets, vec![edit])
    }

    pub(super) fn relist_editor(&mut self) {
        if let Some(editor) = &mut self.tag_editor {
            editor.relist(&self.all_tags);
        }
    }
}

fn read_editor_tags_command(targets: Arc<[PathBuf]>) -> Task<Message> {
    let read = async move {
        let read = move || {
            let tags = TargetTags::read(&targets);
            (targets, tags)
        };
        let read = tokio::task::spawn_blocking(read).await;
        read.expect("读标签的线程不会崩")
    };
    Task::perform(read, |(targets, tags)| {
        Message::Tags(TagMessage::EditorTagsRead { targets, tags })
    })
}
