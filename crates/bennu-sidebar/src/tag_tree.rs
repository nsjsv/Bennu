//! 侧栏「标签」一组列哪些行：名字按层排成树，有下层的能展开收起，没勾选的收在「所有标签」里。主程序和选择窗共用，怎么画
//! 由两边自己来。同名不同色合成一行：树按名字分层，红「工作」和蓝「工作」下面是同一些下层。

use std::collections::{BTreeMap, BTreeSet};

use file_core::{tag_key, tag_levels, Tag, TagColor};

use crate::{SidebarOrder, TagList};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagFold {
    Leaf,
    Folded,
    Unfolded,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagTreeRow {
    /// 这一层的名字（「发票」）。
    pub label: String,
    /// 从最上层起的完整名字（「工作/发票」）：点开按这一支找。
    pub scope: String,
    /// `scope` 的比较写法：展开状态按它记。
    pub key: String,
    pub depth: usize,
    /// 正好叫这个名字的标签有哪些颜色，按 `TagColor::ALL` 的顺序。只因为下层才有的上层（只打过
    /// 「工作/发票」时的「工作」）是空的。
    pub colors: Vec<TagColor>,
    pub fold: TagFold,
    /// 勾选了，一直列在侧栏；没勾选的在「所有标签」里。下层跟着最上层。
    pub ticked: bool,
}

/// 侧栏这一组现在的样子。各行在标签、清单、先后、展开的变了时重列一次（[`Self::relist`]），画的时候直接用：标签上千个时
/// 每帧都排一遍会卡。
#[derive(Debug, Clone, Default)]
pub struct SidebarTagTree {
    /// 展开着的那些行的 `key`；没在里面的收着。
    unfolded: BTreeSet<String>,
    /// 「所有标签」点开着。
    all_shown: bool,
    rows: Vec<TagTreeRow>,
}

impl SidebarTagTree {
    /// 全部标签，勾没勾选的都有。
    pub fn rows(&self) -> &[TagTreeRow] {
        &self.rows
    }

    /// 一直列着的行。
    pub fn listed(&self) -> impl Iterator<Item = &TagTreeRow> {
        self.rows.iter().filter(|row| row.ticked)
    }

    /// 没勾选的，收在「所有标签」里的行。
    pub fn tucked(&self) -> impl Iterator<Item = &TagTreeRow> {
        self.rows.iter().filter(|row| !row.ticked)
    }

    pub fn all_shown(&self) -> bool {
        self.all_shown
    }

    pub fn toggle_all(&mut self) {
        self.all_shown = !self.all_shown;
    }

    /// 展开、收起 `key` 那一行；之后要重列。
    pub fn toggle_fold(&mut self, key: String) {
        if !self.unfolded.remove(&key) {
            self.unfolded.insert(key);
        }
    }

    /// 展开 `key` 那一行。之后要重列。
    pub fn unfold(&mut self, key: String) {
        self.unfolded.insert(key);
    }

    /// 露出 `key` 那一行：它上面的各层都展开。之后要重列。
    pub fn reveal(&mut self, key: &str) {
        let above = tag_levels(key).map(|(scope, _)| scope);
        let above = above.filter(|scope| scope.len() < key.len());
        self.unfolded.extend(above.map(str::to_owned));
    }

    pub fn relist(&mut self, all: &[Tag], list: &TagList, order: &SidebarOrder) {
        self.rows = order.tag_rows(tag_tree_rows(all, &self.unfolded));
        for row in &mut self.rows {
            row.ticked = list.shown_in_sidebar(&row.key);
        }
    }
}

/// 全部标签照侧栏的先后排成一串，下层跟在上层后面，同名的几种颜色挨着、照颜色的固定顺序。
pub fn tags_in_order(all: &[Tag], order: &SidebarOrder) -> Vec<Tag> {
    let every_level = all.iter().flat_map(|tag| {
        let key = tag.name.key();
        let levels = tag_levels(&key).map(|(scope, _)| scope.to_owned());
        levels.collect::<Vec<_>>()
    });
    let rows = order.tag_rows(tag_tree_rows(all, &every_level.collect()));
    let mut by_name: BTreeMap<String, BTreeMap<TagColor, &Tag>> = BTreeMap::new();
    for tag in all {
        let colors = by_name.entry(tag.name.key()).or_default();
        colors.insert(tag.color, tag);
    }
    rows.iter()
        .filter_map(|row| by_name.get(&row.key))
        .flat_map(BTreeMap::values)
        .map(|tag| (*tag).clone())
        .collect()
}

/// `unfolded` 是展开着的那些行的 `key`；没在里面的收着。勾没勾选不看，都当勾选了。
pub(crate) fn tag_tree_rows(known: &[Tag], unfolded: &BTreeSet<String>) -> Vec<TagTreeRow> {
    // 按逐层的比较写法排：按整串排，「a-b」会插进「a」和「a/c」中间，下层就不挨着上层了。
    let mut nodes: BTreeMap<Vec<String>, TagTreeRow> = BTreeMap::new();
    for tag in known {
        let name = tag.name.as_str();
        let mut levels = Vec::new();
        for (scope, label) in tag_levels(name) {
            levels.push(tag_key(label));
            let node = nodes.entry(levels.clone()).or_insert_with(|| TagTreeRow {
                label: label.to_owned(),
                scope: scope.to_owned(),
                key: tag_key(scope),
                depth: levels.len() - 1,
                colors: Vec::new(),
                fold: TagFold::Leaf,
                ticked: true,
            });
            if scope.len() == name.len() && !node.colors.contains(&tag.color) {
                node.colors.push(tag.color);
                node.colors.sort();
            }
        }
    }
    let nodes = nodes.into_iter().collect::<Vec<_>>();
    let mut rows = Vec::new();
    let mut folded_at = None;
    for (index, (levels, row)) in nodes.iter().enumerate() {
        if folded_at.is_some_and(|depth| row.depth > depth) {
            continue;
        }
        folded_at = None;
        let has_children = nodes
            .get(index + 1)
            .is_some_and(|(next, _)| next.len() > levels.len() && next.starts_with(levels));
        let fold = if !has_children {
            TagFold::Leaf
        } else if unfolded.contains(&row.key) {
            TagFold::Unfolded
        } else {
            folded_at = Some(row.depth);
            TagFold::Folded
        };
        rows.push(TagTreeRow {
            fold,
            ..row.clone()
        });
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use file_core::TagName;

    fn tag(name: &str, color: TagColor) -> Tag {
        Tag {
            name: TagName::parse(name).unwrap(),
            color,
        }
    }

    fn unfolded(keys: &[&str]) -> BTreeSet<String> {
        keys.iter().map(|key| (*key).to_owned()).collect()
    }

    fn outline<'a>(
        rows: impl IntoIterator<Item = &'a TagTreeRow>,
    ) -> Vec<(usize, &'a str, TagFold)> {
        rows.into_iter()
            .map(|row| (row.depth, row.label.as_str(), row.fold))
            .collect()
    }

    #[test]
    fn levels_nest_under_the_level_above_and_start_folded() {
        let known = [
            tag("Work", TagColor::Red),
            tag("work-old", TagColor::Gray),
            tag("work/Invoices/2026", TagColor::Blue),
        ];
        let rows = tag_tree_rows(&known, &BTreeSet::new());
        assert_eq!(
            outline(&rows),
            [(0, "Work", TagFold::Folded), (0, "work-old", TagFold::Leaf)]
        );

        let rows = tag_tree_rows(&known, &unfolded(&["work", "work/invoices"]));
        assert_eq!(
            outline(&rows),
            [
                (0, "Work", TagFold::Unfolded),
                (1, "Invoices", TagFold::Unfolded),
                (2, "2026", TagFold::Leaf),
                (0, "work-old", TagFold::Leaf),
            ]
        );
        assert_eq!(rows[2].scope, "work/Invoices/2026");
        assert_eq!(rows[1].colors, [], "nobody tagged work/Invoices itself");
    }

    #[test]
    fn one_name_in_several_colors_is_one_row() {
        let known = [
            tag("工作", TagColor::Blue),
            tag("工作", TagColor::Red),
            tag("工作/发票", TagColor::Green),
        ];
        let rows = tag_tree_rows(&known, &unfolded(&["工作"]));
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].colors, [TagColor::Red, TagColor::Blue]);
        assert_eq!(rows[1].colors, [TagColor::Green]);
    }

    #[test]
    fn tags_in_a_line_follow_the_sidebar_order_with_levels_below_right_after() {
        let all = [
            tag("家", TagColor::Red),
            tag("工作/发票", TagColor::Blue),
            tag("生活", TagColor::Red),
            tag("生活", TagColor::Blue),
        ];
        let mut order = SidebarOrder::default();
        order.set_tags(["生活", "工作"].map(str::to_owned).to_vec());
        let names: Vec<String> = tags_in_order(&all, &order)
            .iter()
            .map(|tag| format!("{} {}", tag.name.as_str(), tag.color.as_str()))
            .collect();
        assert_eq!(names, ["生活 red", "生活 blue", "工作/发票 blue", "家 red"]);
    }

    /// 没勾选的连着下层收进「所有标签」，露出一个下级时它上面的都展开。
    #[test]
    fn unchecked_tags_are_tucked_away_with_everything_below_them() {
        let known = [
            tag("工作/发票/2026", TagColor::Red),
            tag("生活", TagColor::Blue),
        ];
        let mut list = TagList::default();
        list.show_in_sidebar("工作", false);
        let mut tree = SidebarTagTree::default();
        tree.reveal("工作/发票/2026");
        tree.relist(&known, &list, &SidebarOrder::default());
        assert_eq!(outline(tree.listed()), [(0, "生活", TagFold::Leaf)]);
        assert_eq!(
            outline(tree.tucked()),
            [
                (0, "工作", TagFold::Unfolded),
                (1, "发票", TagFold::Unfolded),
                (2, "2026", TagFold::Leaf),
            ]
        );
        assert_eq!(tree.rows().len(), 4, "「所有标签」一页两样都列");
    }
}
