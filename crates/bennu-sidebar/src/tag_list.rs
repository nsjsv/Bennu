//! 标签清单：建过的、不在侧栏列的、放进右键菜单那一排圆点的。标签本身在文件上，搜索服务数得出有哪些；这里记的是
//! 文件上看不出来的那几样。存在设置里，主程序和文件选择窗口读同一份。先后在 [`crate::SidebarOrder`]。

use std::collections::BTreeSet;

use bennu_localization::{tr_in, UiLanguage};
use file_core::{tag_levels, Tag, TagBranch, TagColor, TagName, TagNameError};
use serde::{Deserialize, Serialize};

use crate::SidebarOrder;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagList {
    /// 建过的：没有文件带着也列着，删掉才没。
    kept: Vec<Tag>,
    /// 不在侧栏列的，名字的比较写法。只记最上层，下层跟着上层走。
    #[serde(default)]
    hidden: BTreeSet<String>,
    /// 常用的，照右键菜单里的先后。
    #[serde(default)]
    favorites: Vec<Tag>,
}

impl TagList {
    /// 第一次用时的样子：七种颜色各一个标签，都常用；先后照颜色的，记进 `order`。
    pub fn first(language: UiLanguage, order: &mut SidebarOrder) -> Self {
        let kept: Vec<Tag> = TagColor::ALL
            .into_iter()
            .map(|color| {
                let name = match color {
                    TagColor::Red => tr_in!(language, "Red"),
                    TagColor::Orange => tr_in!(language, "Orange"),
                    TagColor::Yellow => tr_in!(language, "Yellow"),
                    TagColor::Green => tr_in!(language, "Green"),
                    TagColor::Blue => tr_in!(language, "Blue"),
                    TagColor::Purple => tr_in!(language, "Purple"),
                    TagColor::Gray => tr_in!(language, "Gray"),
                };
                Tag {
                    name: TagName::parse(&name).expect("颜色的名字是合法的标签名"),
                    color,
                }
            })
            .collect();
        order.arrange_tags(&kept);
        Self {
            favorites: kept.clone(),
            kept,
            hidden: BTreeSet::new(),
        }
    }

    /// 全部标签：建过的、常用的和 `known`（索引里的）合起来，按名字的比较写法再按颜色排。常用的没有文件带着了也在：设置里
    /// 点掉它的星要有那一行。
    pub fn all(&self, known: &[Tag]) -> Vec<Tag> {
        let mut all: Vec<((String, TagColor), &Tag)> = self
            .kept
            .iter()
            .chain(&self.favorites)
            .chain(known)
            .map(|tag| (tag.identity(), tag))
            .collect();
        all.sort_by(|(left, _), (right, _)| left.cmp(right));
        all.dedup_by(|(later, _), (kept, _)| later == kept);
        all.into_iter().map(|(_, tag)| tag.clone()).collect()
    }

    pub fn favorites(&self) -> &[Tag] {
        &self.favorites
    }

    pub fn is_favorite(&self, tag: &Tag) -> bool {
        position(&self.favorites, tag).is_some()
    }

    /// 放进常用的（排在最后）、拿出来。
    pub fn toggle_favorite(&mut self, tag: Tag) {
        match position(&self.favorites, &tag) {
            Some(place) => drop(self.favorites.remove(place)),
            None => self.favorites.push(tag),
        }
    }

    /// 常用的照 `shown` 的先后排；`shown` 里没有的（拖的时候刚放进来）留在最后。
    pub fn arrange_favorites(&mut self, shown: &[Tag]) {
        self.favorites
            .sort_by_key(|tag| position(shown, tag).unwrap_or(shown.len()));
    }

    /// 记下建了这个标签。
    pub fn keep(&mut self, tag: Tag) {
        if position(&self.kept, &tag).is_none() {
            self.kept.push(tag);
        }
    }

    /// 比较写法是 `key` 的那一行在不在侧栏里列：看它最上面那一层。
    pub fn shown_in_sidebar(&self, key: &str) -> bool {
        !self.hidden.contains(top_level(key))
    }

    pub fn show_in_sidebar(&mut self, key: &str, shown: bool) {
        let top = top_level(key);
        match shown {
            true => drop(self.hidden.remove(top)),
            false => drop(self.hidden.insert(top.to_owned())),
        }
    }

    /// 整支去掉。没列在侧栏的照记着：撤销以后回来时还是不列。
    pub fn forget(&mut self, branch: &TagBranch) {
        for tags in [&mut self.kept, &mut self.favorites] {
            tags.retain(|tag| !branch.holds(tag));
        }
    }

    /// 整支改叫 `to`。最上层改成另一个最上层的名字时，侧栏列不列跟着走；还剩下叫原来名字的（`branch` 只是其中一种
    /// 颜色）时原来的照旧。
    pub fn rename(
        &mut self,
        branch: &TagBranch,
        to: &TagName,
        name_remains: bool,
    ) -> Result<(), TagNameError> {
        for tags in [&mut self.kept, &mut self.favorites] {
            let mut renamed: Vec<Tag> = Vec::with_capacity(tags.len());
            for tag in tags.iter() {
                let name = match branch.holds(tag) {
                    true => tag.name.moved_under(&branch.name, to)?,
                    false => tag.name.clone(),
                };
                push_new(
                    &mut renamed,
                    Tag {
                        name,
                        color: tag.color,
                    },
                );
            }
            *tags = renamed;
        }
        let (old, new) = (branch.name.key(), to.key());
        let was_hidden = match name_remains {
            true => self.hidden.contains(&old),
            false => self.hidden.remove(&old),
        };
        if was_hidden && top_level(&new) == new {
            self.hidden.insert(new);
        }
        Ok(())
    }

    /// 正好叫 `name` 的（`from` 是哪种颜色，没写是全部）换成 `to`。
    pub fn recolor(&mut self, name: &TagName, from: Option<TagColor>, to: TagColor) {
        let key = name.key();
        for tags in [&mut self.kept, &mut self.favorites] {
            let mut recolored: Vec<Tag> = Vec::with_capacity(tags.len());
            for tag in tags.iter() {
                let changes = tag.name.key() == key && from.is_none_or(|color| tag.color == color);
                push_new(
                    &mut recolored,
                    Tag {
                        name: tag.name.clone(),
                        color: if changes { to } else { tag.color },
                    },
                );
            }
            *tags = recolored;
        }
    }

    /// 把从 `before` 到 `after` 的那次改动再做一遍；之后别的改动留着。
    pub fn replay(&mut self, before: &Self, after: &Self) {
        replay_list(&mut self.kept, &before.kept, &after.kept);
        replay_list(&mut self.favorites, &before.favorites, &after.favorites);
        self.hidden
            .retain(|key| after.hidden.contains(key) || !before.hidden.contains(key));
        let come = after.hidden.difference(&before.hidden);
        self.hidden.extend(come.cloned());
    }
}

/// `current` 里去掉那次改动去掉的，加上那次加上的，放在当时的位置。
pub fn replay_list<T: Clone + PartialEq>(current: &mut Vec<T>, before: &[T], after: &[T]) {
    current.retain(|item| after.contains(item) || !before.contains(item));
    for (place, item) in after.iter().enumerate() {
        if !before.contains(item) && !current.contains(item) {
            // 之后又去掉了别的时，当时的位置可能比现在的一串还长。
            current.insert(place.min(current.len()), item.clone());
        }
    }
}

fn top_level(key: &str) -> &str {
    let (top, _) = tag_levels(key).next().expect("名字至少有一层");
    top
}

fn position(tags: &[Tag], tag: &Tag) -> Option<usize> {
    let identity = tag.identity();
    tags.iter().position(|known| known.identity() == identity)
}

fn push_new(tags: &mut Vec<Tag>, tag: Tag) {
    if position(tags, &tag).is_none() {
        tags.push(tag);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(name: &str, color: TagColor) -> Tag {
        Tag {
            name: TagName::parse(name).unwrap(),
            color,
        }
    }

    fn branch(name: &str, color: Option<TagColor>) -> TagBranch {
        TagBranch {
            name: TagName::parse(name).unwrap(),
            color,
        }
    }

    /// 没有文件带着的、只有文件带着的都列；同一个标签只有一份。
    #[test]
    fn made_tags_stay_listed_beside_the_ones_on_files() {
        let mut list = TagList::default();
        list.keep(tag("Work", TagColor::Red));
        list.keep(tag("work", TagColor::Red));
        let known = [tag("travel", TagColor::Blue), tag("work", TagColor::Red)];
        assert_eq!(
            list.all(&known),
            [tag("travel", TagColor::Blue), tag("Work", TagColor::Red)]
        );
        assert_eq!(list.all(&[]), [tag("Work", TagColor::Red)]);
    }

    #[test]
    fn the_first_list_has_every_color_in_order_as_a_favorite() {
        for language in [UiLanguage::English, UiLanguage::Chinese] {
            let mut order = SidebarOrder::default();
            let list = TagList::first(language, &mut order);
            let listed = crate::tags_in_order(&list.all(&[]), &order);
            let colors: Vec<TagColor> = listed.iter().map(|tag| tag.color).collect();
            assert_eq!(colors, TagColor::ALL);
            assert_eq!(list.favorites().len(), TagColor::ALL.len());
        }
    }

    /// 常用的没有文件带着了也列着：不然设置里没有那一行，星点不掉。
    #[test]
    fn a_favorite_no_file_carries_is_still_listed() {
        let mut list = TagList::default();
        let lent = tag("别处打的", TagColor::Blue);
        list.toggle_favorite(lent.clone());
        assert_eq!(list.all(&[]), [lent]);
    }

    /// 拖着的时候清单也可能变：刚去掉的不会回来，刚放进来的留在最后。
    #[test]
    fn favorites_take_the_order_they_were_dragged_into() {
        let mut list = TagList::default();
        let [one, two, three, late] =
            ["甲", "乙", "丙", "晚来的"].map(|name| tag(name, TagColor::Red));
        for favorite in [&one, &two, &late] {
            list.toggle_favorite(favorite.clone());
        }
        list.arrange_favorites(&[three, two.clone(), one.clone()]);
        assert_eq!(list.favorites(), [two, one, late]);
    }

    /// 改名连下层、常用的、藏着的一起；撤销回到原来那样，之后加的别的标签还在。
    #[test]
    fn a_renamed_branch_can_be_taken_back_without_losing_later_tags() {
        let mut list = TagList::default();
        for name in ["工作", "生活", "工作/发票"] {
            list.keep(tag(name, TagColor::Red));
        }
        list.toggle_favorite(tag("工作/发票", TagColor::Red));
        list.show_in_sidebar("工作", false);
        let before = list.clone();

        list.rename(
            &branch("工作", None),
            &TagName::parse("公司").unwrap(),
            false,
        )
        .unwrap();
        assert_eq!(list.kept[2], tag("公司/发票", TagColor::Red));
        assert!(list.is_favorite(&tag("公司/发票", TagColor::Red)));
        assert!(!list.shown_in_sidebar("公司/发票") && list.shown_in_sidebar("工作"));
        let after = list.clone();

        list.keep(tag("以后", TagColor::Blue));
        list.replay(&after, &before);
        assert_eq!(list.kept[..3], before.kept);
        assert_eq!(list.kept[3], tag("以后", TagColor::Blue));
        assert_eq!(list.favorites, before.favorites);
        assert_eq!(list.hidden, before.hidden);
    }

    /// 同名的两种颜色改成一种：合成一个。
    #[test]
    fn two_colors_of_a_name_merge_when_given_the_same_color() {
        let mut list = TagList::default();
        list.keep(tag("工作", TagColor::Red));
        list.keep(tag("工作", TagColor::Blue));
        list.keep(tag("工作/发票", TagColor::Blue));
        let name = TagName::parse("工作").unwrap();
        list.recolor(&name, Some(TagColor::Red), TagColor::Blue);
        assert_eq!(
            list.kept,
            [
                tag("工作", TagColor::Blue),
                tag("工作/发票", TagColor::Blue)
            ]
        );
    }
}
