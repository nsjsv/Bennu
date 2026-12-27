//! 侧栏里各组、组里各项的先后：用户拖着换过的才记，没换过的照本来的样子排。主程序记，文件选择窗口照着排。
//! 收藏、智能文件夹自己就是有先后的一串，直接改那一串，不在这里记。

use std::collections::{BTreeMap, HashMap, HashSet};

use file_core::{tag_levels, Tag};
use serde::{Deserialize, Serialize};

use crate::tag_tree::TagTreeRow;

/// 回收站那一项的键（别的项用路径、编号）。
pub const TRASH_KEY: &str = "trash";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SidebarSection {
    /// 主目录这些位置、回收站、LocalSend。
    Places,
    Favorites,
    SmartFolders,
    Tags,
    Network,
    Devices,
}

impl SidebarSection {
    /// 没换过时的先后。
    const ALL: [Self; 6] = [
        Self::Places,
        Self::Favorites,
        Self::SmartFolders,
        Self::Tags,
        Self::Network,
        Self::Devices,
    ];

    /// 记在设置里的名字。
    fn name(self) -> &'static str {
        match self {
            Self::Places => "places",
            Self::Favorites => "favorites",
            Self::SmartFolders => "smart-folders",
            Self::Tags => "tags",
            Self::Network => "network",
            Self::Devices => "devices",
        }
    }
}

/// 收着的几组。主程序记着，文件选择窗口打开时照着收。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct FoldedSections(Vec<SidebarSection>);

impl FoldedSections {
    pub fn contains(&self, section: SidebarSection) -> bool {
        self.0.contains(&section)
    }

    pub fn toggle(&mut self, section: SidebarSection) {
        if !self.unfold(section) {
            self.0.push(section);
        }
    }

    /// 本来收着的返回真。
    pub fn unfold(&mut self, section: SidebarSection) -> bool {
        let folded = self.0.len();
        self.0.retain(|known| *known != section);
        self.0.len() < folded
    }
}

/// 字段名就是存在设置里的样子。记着的组、项现在可以不在（拔掉的盘、清空了的标签），回来时还排在原来那里。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidebarOrder {
    #[serde(default)]
    sections: Vec<String>,
    /// 每组里各项的键，按组的名字。
    #[serde(default)]
    entries: BTreeMap<String, Vec<String>>,
}

impl SidebarOrder {
    pub fn sections(&self) -> Vec<SidebarSection> {
        arranged(SidebarSection::ALL.to_vec(), &self.sections, |section| {
            section.name()
        })
    }

    /// 侧栏上画着的几组换成了 `shown` 的先后。
    pub fn arrange_sections(&mut self, shown: &[SidebarSection]) {
        let names = |sections: &[SidebarSection]| -> Vec<String> {
            sections
                .iter()
                .map(|section| section.name().to_owned())
                .collect()
        };
        self.sections = remembered(names(shown), &names(&self.sections()));
    }

    /// `section` 组的几项照记着的先后排；没记过的（新插的盘）跟在后面，照本来的先后。`key` 是认得出那一项的键。
    pub fn entries<T>(
        &self,
        section: SidebarSection,
        entries: Vec<T>,
        key: impl Fn(&T) -> &str,
    ) -> Vec<T> {
        match self.entries.get(section.name()) {
            Some(record) => arranged(entries, record, key),
            None => entries,
        }
    }

    /// `section` 组里并排的几项换成了 `shown` 的先后。
    pub fn arrange_entries(&mut self, section: SidebarSection, shown: Vec<String>) {
        let record = self.entries.entry(section.name().to_owned()).or_default();
        *record = remembered(shown, record);
    }

    /// 全部标签拖成了 `shown` 的先后。只在同一层的几个之间算：真正排成什么样看 [`crate::tags_in_order`]，下层总跟着
    /// 上层，拖出去的回到上层下面。
    pub fn arrange_tags(&mut self, shown: &[Tag]) {
        let mut keys = Vec::new();
        let mut listed = HashSet::new();
        for tag in shown {
            let key = tag.name.key();
            for (scope, _) in tag_levels(&key) {
                if listed.insert(scope.to_owned()) {
                    keys.push(scope.to_owned());
                }
            }
        }
        self.arrange_entries(SidebarSection::Tags, keys);
    }

    /// `section` 组里记着的键换一个：`renames` 是旧的、新的。换了什么返回真。
    pub fn rename_entries<'a>(
        &mut self,
        section: SidebarSection,
        renames: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> bool {
        let Some(record) = self.entries.get_mut(section.name()) else {
            return false;
        };
        let mut renamed = false;
        for (old, new) in renames {
            let Some(place) = record.iter().position(|key| key == old && old != new) else {
                continue;
            };
            match record.iter().any(|key| key == new) {
                true => drop(record.remove(place)),
                false => new.clone_into(&mut record[place]),
            }
            renamed = true;
        }
        renamed
    }

    /// 标签记着的先后：名字的比较写法。
    pub fn tags(&self) -> &[String] {
        self.entries
            .get(SidebarSection::Tags.name())
            .map_or(&[], Vec::as_slice)
    }

    pub fn set_tags(&mut self, keys: Vec<String>) {
        self.entries
            .insert(SidebarSection::Tags.name().to_owned(), keys);
    }

    /// 标签树照记着的先后排：每一层里各自排，下层跟着上层走。
    pub fn tag_rows(&self, rows: Vec<TagTreeRow>) -> Vec<TagTreeRow> {
        match self.entries.get(SidebarSection::Tags.name()) {
            Some(record) => arranged_tree(rows, record),
            None => rows,
        }
    }
}

fn arranged<T>(mut items: Vec<T>, record: &[String], key: impl Fn(&T) -> &str) -> Vec<T> {
    let ranks: HashMap<&str, usize> = record
        .iter()
        .enumerate()
        .map(|(rank, key)| (key.as_str(), rank))
        .collect();
    // 稳定的排序：没记过的都排在最后，之间不换。
    items.sort_by_key(|item| ranks.get(key(item)).copied().unwrap_or(record.len()));
    items
}

fn arranged_tree(rows: Vec<TagTreeRow>, record: &[String]) -> Vec<TagTreeRow> {
    // 一项和它下面的几层是一块。
    let mut blocks: Vec<(TagTreeRow, Vec<TagTreeRow>)> = Vec::new();
    for row in rows {
        match blocks.last_mut() {
            Some((top, below)) if row.depth > top.depth => below.push(row),
            _ => blocks.push((row, Vec::new())),
        }
    }
    arranged(blocks, record, |(top, _)| &top.key)
        .into_iter()
        .flat_map(|(top, below)| std::iter::once(top).chain(arranged_tree(below, record)))
        .collect()
}

/// 新的记录：`shown` 的先后，原来记着、现在不在的跟在它原来的前一个后面。
fn remembered(shown: Vec<String>, record: &[String]) -> Vec<String> {
    let mut remembered = shown;
    for (index, absent) in record.iter().enumerate() {
        if remembered.contains(absent) {
            continue;
        }
        let place = index.checked_sub(1).map_or(0, |before| {
            let before = remembered.iter().position(|key| *key == record[before]);
            before.expect("前一个不是画着的就是刚放回去的") + 1
        });
        remembered.insert(place, absent.clone());
    }
    remembered
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use file_core::{Tag, TagColor, TagName};

    use super::*;
    use crate::tag_tree::tag_tree_rows;

    fn keys(keys: &[&str]) -> Vec<String> {
        keys.iter().map(|key| (*key).to_owned()).collect()
    }

    #[test]
    fn a_disk_that_was_unplugged_comes_back_where_it_was_and_a_new_one_goes_last() {
        let mut order = SidebarOrder::default();
        order.arrange_entries(SidebarSection::Devices, keys(&["b", "a", "c"]));
        // a 拔掉以后，把 c 拖到了最前。
        order.arrange_entries(SidebarSection::Devices, keys(&["c", "b"]));
        let shown = |present: &[&'static str]| {
            order.entries(SidebarSection::Devices, present.to_vec(), |key| key)
        };
        assert_eq!(shown(&["a", "b", "c"]), ["c", "b", "a"]);
        assert_eq!(shown(&["new", "a", "b"]), ["b", "a", "new"]);
    }

    #[test]
    fn a_group_that_is_not_shown_keeps_its_place_between_the_others() {
        use SidebarSection::*;
        let mut order = SidebarOrder::default();
        // 没有标签、没有智能文件夹时把设备拖到了最上面。
        order.arrange_sections(&[Devices, Places, Favorites, Network]);
        assert_eq!(
            order.sections(),
            [Devices, Places, Favorites, SmartFolders, Tags, Network]
        );
    }

    #[test]
    fn tags_are_arranged_level_by_level_with_their_sub_tags_following() {
        let known: Vec<Tag> = ["工作/发票", "工作/合同", "生活"]
            .into_iter()
            .map(|name| Tag {
                name: TagName::parse(name).unwrap(),
                color: TagColor::Red,
            })
            .collect();
        let rows = || tag_tree_rows(&known, &BTreeSet::from(["工作".to_owned()]));
        let labels = |rows: Vec<TagTreeRow>| -> Vec<String> {
            rows.into_iter().map(|row| row.label).collect()
        };
        let mut order = SidebarOrder::default();
        let natural = labels(rows());
        assert_eq!(labels(order.tag_rows(rows())), natural, "没换过");
        order.arrange_entries(SidebarSection::Tags, keys(&["生活", "工作"]));
        order.arrange_entries(SidebarSection::Tags, keys(&["工作/合同", "工作/发票"]));
        assert_eq!(
            labels(order.tag_rows(rows())),
            ["生活", "工作", "合同", "发票"]
        );
    }
}
