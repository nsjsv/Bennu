//! 设置「标签」一页列的各行。和别处列的一起在 `relist_tags` 里算好：标签多时每次更新都现算，光找同名的就要两两比一遍。

use std::collections::HashMap;
use std::sync::Arc;

use bennu_sidebar::TagList;
use file_core::{Tag, TagBranch};
use file_search::KnownTags;

use super::branches::filter_of;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TagLine {
    pub(crate) tag: Tag,
    /// 改它要改的那一支：这个名字只有一种颜色时，它的下层是什么颜色都跟着走。
    pub(crate) branch: TagBranch,
    pub(crate) files: u64,
    pub(crate) is_favorite: bool,
    /// 列不列在侧栏；下层跟着最上层走，没有自己的。
    pub(crate) in_sidebar: Option<bool>,
}

pub(super) fn tag_lines(all: &[Tag], known: &KnownTags, list: &TagList) -> Arc<[TagLine]> {
    let mut colors: HashMap<String, usize> = HashMap::new();
    for tag in all {
        *colors.entry(tag.name.key()).or_default() += 1;
    }
    let line = |tag: &Tag| {
        let key = tag.name.key();
        let branch = TagBranch {
            name: tag.name.clone(),
            color: (colors[&key] > 1).then_some(tag.color),
        };
        TagLine {
            files: known.files(&filter_of(&branch)),
            is_favorite: list.is_favorite(tag),
            in_sidebar: tag
                .name
                .above()
                .is_none()
                .then(|| list.shown_in_sidebar(&key)),
            tag: tag.clone(),
            branch,
        }
    };
    all.iter().map(line).collect()
}
