//! 按标签找的条件，和索引里有哪些标签、各几个文件。

use file_core::{Tag, TagColor};
use serde::{Deserialize, Serialize};

/// 按标签找的条件，两组同时成立。
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TagFilters {
    pub wanted: Vec<TagFilter>,
    pub join: TagJoin,
    /// 一个都不能有。
    pub unwanted: Vec<TagFilter>,
}

/// 要有的几个怎么并。不到两个时没有区别，一律是 [`TagJoin::All`]：同样的条件只有一种写法。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum TagJoin {
    #[default]
    All,
    Any,
}

/// 只按这一个标签找。
impl From<TagFilter> for TagFilters {
    fn from(tag: TagFilter) -> Self {
        Self {
            wanted: vec![tag],
            ..Self::default()
        }
    }
}

impl TagFilters {
    pub fn is_empty(&self) -> bool {
        self.wanted.is_empty() && self.unwanted.is_empty()
    }

    pub fn wants(&self, tag: &TagFilter) -> bool {
        self.wanted.iter().any(|known| known.same_tag(tag))
    }

    /// 在条件里：要有它，或者不要它。
    pub fn uses(&self, tag: &TagFilter) -> bool {
        self.wants(tag) || self.unwanted.iter().any(|known| known.same_tag(tag))
    }

    /// 一个标签只在一组里：要有的、不要的互相替掉。
    pub fn want(&mut self, tag: TagFilter) {
        self.remove(&tag);
        self.wanted.push(tag);
    }

    pub fn exclude(&mut self, tag: TagFilter) {
        self.remove(&tag);
        self.unwanted.push(tag);
    }

    pub fn remove(&mut self, tag: &TagFilter) {
        self.wanted.retain(|known| !known.same_tag(tag));
        self.unwanted.retain(|known| !known.same_tag(tag));
        if self.wanted.len() < 2 {
            self.join = TagJoin::All;
        }
    }

    pub fn turn_join(&mut self) {
        self.join = match self.join {
            TagJoin::All => TagJoin::Any,
            TagJoin::Any => TagJoin::All,
        };
    }

    /// `branch` 这一支改叫 `to` 了：按它、按它下面的找的跟着换名字。
    pub fn rename(&mut self, branch: &TagFilter, to: &file_core::TagName) {
        let old = file_core::tag_key(&branch.name);
        for tag in self.wanted.iter_mut().chain(&mut self.unwanted) {
            let key = file_core::tag_key(&tag.name);
            if tag.color == branch.color && file_core::tag_in_scope(&key, &old) {
                let below = file_core::tag_levels(&tag.name)
                    .skip(file_core::tag_levels(&old).count())
                    .map(|(_, level)| format!("/{level}"));
                tag.name = std::iter::once(to.as_str().to_owned())
                    .chain(below)
                    .collect();
            }
        }
    }

    /// 只要这一个标签（点了侧栏的一行）时是它。
    pub fn only(&self) -> Option<&TagFilter> {
        match (&*self.wanted, &*self.unwanted) {
            ([tag], []) => Some(tag),
            _ => None,
        }
    }
}

/// 按标签筛：名字不分大小写；没写颜色时哪种颜色都算（`标签:工作`），写了就要同色（侧栏点的那一个）。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TagFilter {
    pub name: String,
    #[serde(default)]
    pub color: Option<TagColor>,
}

impl TagFilter {
    /// 名字不分大小写；颜色要一样（「任何颜色」和「红色」是两个筛选）。
    pub fn same_tag(&self, other: &Self) -> bool {
        self.color == other.color
            && file_core::tag_key(&self.name) == file_core::tag_key(&other.name)
    }
}

/// 索引里的标签。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownTags {
    /// 出现过的全部标签，按名字排好；同一个标签不同大小写只留一种写法（按字节最小的）。
    pub tags: Vec<Tag>,
    /// 每一支（`tags` 里每个名字的每一层）带着的文件有几个，按名字的比较写法排好。
    pub branches: Vec<TagBranchFiles>,
}

/// 一支标签带着几个文件；一个文件在一支里有几个标签也只算一次。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagBranchFiles {
    /// 名字的比较写法。
    pub scope: String,
    pub files: u64,
    /// 这一支里各种颜色的各几个文件，只记有的。
    pub colors: Vec<(TagColor, u64)>,
}

impl KnownTags {
    /// 按 `filter` 找得到几个文件。
    pub fn files(&self, filter: &TagFilter) -> u64 {
        let scope = file_core::tag_key(&filter.name);
        let Ok(found) = self
            .branches
            .binary_search_by(|branch| branch.scope.as_str().cmp(&scope))
        else {
            return 0;
        };
        let branch = &self.branches[found];
        match filter.color {
            None => branch.files,
            Some(color) => branch
                .colors
                .iter()
                .find(|(known, _)| *known == color)
                .map_or(0, |(_, files)| *files),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一支改名时，正按它、按它下面的找的跟着换；名字只是开头一样的、别的颜色的不动。
    #[test]
    fn renaming_a_branch_follows_into_the_tags_searched_for() {
        let tag = |name: &str, color| TagFilter {
            name: name.to_owned(),
            color,
        };
        let red = Some(TagColor::Red);
        let mut tags = TagFilters {
            wanted: vec![
                tag("工作", None),
                tag("工作/发票", None),
                tag("工作室", None),
            ],
            unwanted: vec![tag("工作", red), tag("工作/合同", None)],
            ..TagFilters::default()
        };
        let to = file_core::TagName::parse("公司").unwrap();
        tags.rename(&tag("工作", None), &to);
        assert_eq!(
            tags.wanted,
            [
                tag("公司", None),
                tag("公司/发票", None),
                tag("工作室", None)
            ]
        );
        assert_eq!(tags.unwanted, [tag("工作", red), tag("公司/合同", None)]);
    }

    /// 一个标签只在一组里；选成「有一个就行」以后拿得只剩一个，和从头只选它是同一个条件。
    #[test]
    fn a_tag_is_wanted_or_unwanted_and_one_alone_has_nothing_to_join() {
        let tag = |name: &str| TagFilter {
            name: name.to_owned(),
            color: None,
        };
        let mut tags = TagFilters::from(tag("工作"));
        tags.want(tag("旅行"));
        tags.turn_join();
        assert_eq!(tags.join, TagJoin::Any);
        tags.exclude(tag("旅行"));
        assert_eq!(tags.unwanted, [tag("旅行")]);
        assert!(!tags.wants(&tag("旅行")) && tags.uses(&tag("旅行")));
        tags.remove(&tag("旅行"));
        assert_eq!(tags, TagFilters::from(tag("工作")));
    }
}
