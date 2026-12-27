//! 一批条目身上的标签：读到的、菜单和小浮窗里点过的改动、点到现在该是什么样子。

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use file_core::{Tag, TagColor, TagEdit};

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

    pub(super) fn grouped(files: impl Iterator<Item = Vec<Tag>>, unavailable: usize) -> Self {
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

/// 菜单、小浮窗里一个标签的状态。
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
            Some((_, count)) if *count == self.items => TagPresence::All,
            Some(_) => TagPresence::Some,
            None => TagPresence::None,
        }
    }

    /// 一项都存不了标签：不给点，写明原因。
    pub(crate) fn none_can_hold_tags(&self) -> bool {
        self.items > 0 && self.unavailable == self.items
    }

    /// 点一下 `tag` 的效果：全都有就都去掉，否则（没有、部分有）都加上。
    pub(super) fn toggle_edit(&self, tag: Tag) -> TagEdit {
        match self.presence(&tag) {
            TagPresence::All => TagEdit::Remove(tag),
            TagPresence::Some | TagPresence::None => TagEdit::Add(tag),
        }
    }
}

/// 一批条目读到的标签和这次点过的改动（按做的顺序）。现在的样子在读到、改动时算好一次，画的时候直接用：
/// 算一遍要把每个条目的标签都过一遍，选中十万个时每帧都算会卡。
#[derive(Debug, Clone, Default)]
pub(crate) struct EditedTags {
    original: Option<TargetTags>,
    edits: Vec<TagEdit>,
    shown: Option<SelectionTags>,
    /// 还没读到就点了的：读到了才知道是加上还是去掉。
    waiting: Vec<Tag>,
}

impl EditedTags {
    /// 现在的样子。读到前是 None。
    pub(crate) fn shown(&self) -> Option<&SelectionTags> {
        self.shown.as_ref()
    }

    /// 读到了：之前点的这时成了改动，要写进文件。
    pub(super) fn accept_read(&mut self, original: TargetTags) -> Vec<TagEdit> {
        self.original = Some(original);
        self.recount();
        let waiting = std::mem::take(&mut self.waiting);
        waiting
            .into_iter()
            .filter_map(|tag| self.toggle(tag))
            .collect()
    }

    /// 点了一个标签，返回要写的改动。
    pub(super) fn toggle(&mut self, tag: Tag) -> Option<TagEdit> {
        let Some(shown) = &self.shown else {
            self.waiting.push(tag);
            return None;
        };
        let edit = shown.toggle_edit(tag);
        self.push(edit.clone());
        Some(edit)
    }

    pub(super) fn push(&mut self, edit: TagEdit) {
        self.edits.push(edit);
        self.recount();
    }

    fn recount(&mut self) {
        self.shown = self
            .original
            .as_ref()
            .map(|original| original.counted(&self.edits));
    }
}
