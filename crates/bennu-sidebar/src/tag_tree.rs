//! 侧栏「标签」一组列哪些行：名字按层排成树，有下层的能展开收起。主程序和选择窗共用，怎么画由两边
//! 自己来。同名不同色合成一行：树按名字分层，红「工作」和蓝「工作」下面是同一些下层。

use std::collections::{BTreeMap, BTreeSet};

use file_core::{tag_key, tag_levels, Tag, TagColor};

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
}

/// `only` 是挑中的颜色：只排这个颜色的标签。`unfolded` 是展开着的那些行的 `key`；没在里面的收着。
pub fn tag_tree_rows(
    known: &[Tag],
    only: Option<TagColor>,
    unfolded: &BTreeSet<String>,
) -> Vec<TagTreeRow> {
    // 按逐层的比较写法排：按整串排，「a-b」会插进「a」和「a/c」中间，下层就不挨着上层了。
    let mut nodes: BTreeMap<Vec<String>, TagTreeRow> = BTreeMap::new();
    for tag in known
        .iter()
        .filter(|tag| only.is_none_or(|color| tag.color == color))
    {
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

    fn outline(rows: &[TagTreeRow]) -> Vec<(usize, &str, TagFold)> {
        rows.iter()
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
        let rows = tag_tree_rows(&known, None, &BTreeSet::new());
        assert_eq!(
            outline(&rows),
            [(0, "Work", TagFold::Folded), (0, "work-old", TagFold::Leaf)]
        );

        let rows = tag_tree_rows(&known, None, &unfolded(&["work", "work/invoices"]));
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
        let rows = tag_tree_rows(&known, None, &unfolded(&["工作"]));
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].colors, [TagColor::Red, TagColor::Blue]);
        assert_eq!(rows[1].colors, [TagColor::Green]);
    }

    #[test]
    fn a_picked_color_keeps_its_tags_and_the_levels_above_them() {
        let known = [
            tag("工作", TagColor::Red),
            tag("工作/发票", TagColor::Blue),
            tag("家/账单", TagColor::Red),
        ];
        let rows = tag_tree_rows(&known, Some(TagColor::Red), &unfolded(&["家", "工作"]));
        assert_eq!(
            outline(&rows),
            [
                (0, "家", TagFold::Unfolded),
                (1, "账单", TagFold::Leaf),
                (0, "工作", TagFold::Leaf),
            ]
        );
        assert_eq!(rows[0].colors, []);
    }
}
