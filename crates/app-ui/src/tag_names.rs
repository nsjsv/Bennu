//! 设置里按名字认标签的几样：清单、先后、智能文件夹里写的 `标签:名字`。整支改名、换色、删除时它们跟着文件一起换，换了什么
//! 随那条撤销记录走。

use bennu_sidebar::{replay_list, TagList};
use file_core::{tag_in_scope, Tag, TagBranch, TagColor, TagName, TagNameError};
use file_search::find_query::rename_query_tags;

use crate::config::UserConfig;
use crate::operation_history::HistoryDirection;

/// 对一支标签做什么。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TagBranchEdit {
    /// 下层跟着走。
    Rename { branch: TagBranch, to: TagName },
    /// 只换正好叫这个名字的，下层不动。
    Recolor { branch: TagBranch, to: TagColor },
    /// 连下层一起。
    Delete(TagBranch),
}

impl TagBranchEdit {
    pub(crate) fn branch(&self) -> &TagBranch {
        match self {
            Self::Rename { branch, .. } | Self::Recolor { branch, .. } | Self::Delete(branch) => {
                branch
            }
        }
    }

    /// 任务记录面板里的一句话。
    pub(crate) fn summary(&self) -> String {
        match self {
            Self::Rename { branch, to } => {
                tr!("Rename tag “%1” to “%2”", branch.name.as_str(), to.as_str())
            }
            Self::Recolor { branch, .. } => {
                tr!("Change the color of tag “%1”", branch.name.as_str())
            }
            Self::Delete(branch) => tr!("Delete tag “%1”", branch.name.as_str()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TagNames {
    list: TagList,
    /// 名字的比较写法（`SidebarOrder::tags`）。
    order: Vec<String>,
    smart_folders: Vec<String>,
}

impl TagNames {
    fn of(config: &UserConfig) -> Self {
        Self {
            list: config.tag_list.clone(),
            order: config.sidebar_order.tags().to_vec(),
            smart_folders: config.smart_folders.clone(),
        }
    }

    fn put_in(self, config: &mut UserConfig) {
        config.tag_list = self.list;
        config.sidebar_order.set_tags(self.order);
        config.smart_folders = self.smart_folders;
    }

    /// `all` 是改之前的全部标签：另一种颜色的还叫原来名字时，认名字的那几样原来的留着。
    fn edit(&mut self, edit: &TagBranchEdit, all: &[Tag]) -> Result<(), TagNameError> {
        match edit {
            TagBranchEdit::Rename { branch, to } => self.rename(branch, to, all)?,
            TagBranchEdit::Recolor { branch, to } => {
                self.list.recolor(&branch.name, branch.color, *to);
            }
            // 先后、智能文件夹照记着：撤销以后回来时还在原处。
            TagBranchEdit::Delete(branch) => self.list.forget(branch),
        }
        Ok(())
    }

    fn rename(
        &mut self,
        branch: &TagBranch,
        to: &TagName,
        all: &[Tag],
    ) -> Result<(), TagNameError> {
        let others: Vec<String> = all
            .iter()
            .filter(|tag| !branch.holds(tag))
            .map(|tag| tag.name.key())
            .collect();
        let remains = |scope: &str| others.iter().any(|name| tag_in_scope(name, scope));
        let old = branch.name.key();
        self.list.rename(branch, to, remains(&old))?;
        let mut order: Vec<String> = Vec::with_capacity(self.order.len());
        let mut put = |key: String| {
            if !order.contains(&key) {
                order.push(key);
            }
        };
        for key in &self.order {
            if !tag_in_scope(key, &old) {
                put(key.clone());
                continue;
            }
            if remains(key) {
                put(key.clone());
            }
            put(TagName::parse(key)?.moved_under(&branch.name, to)?.key());
        }
        self.order = order;
        if remains(&old) {
            return Ok(());
        }
        for query in &mut self.smart_folders {
            *query = rename_query_tags(query, |name| {
                let renamed =
                    tag_in_scope(&name.key(), &old).then(|| name.moved_under(&branch.name, to))?;
                // 太长的在 `list.rename` 那里就拦下了：清单里没有的名字才会到这里，照旧。
                renamed.ok()
            });
        }
        Ok(())
    }

    fn replay(&mut self, before: &Self, after: &Self) {
        self.list.replay(&before.list, &after.list);
        replay_list(&mut self.order, &before.order, &after.order);
        replay_list(
            &mut self.smart_folders,
            &before.smart_folders,
            &after.smart_folders,
        );
    }
}

/// 整支改一次标签时设置里换了什么。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TagNamesChange {
    before: TagNames,
    after: TagNames,
    edit: TagBranchEdit,
}

impl TagNamesChange {
    /// 换进设置里，返回换了什么。`all` 是改之前的全部标签。新名字太长时什么都不换。
    pub(crate) fn make(
        edit: TagBranchEdit,
        all: &[Tag],
        config: &mut UserConfig,
    ) -> Result<Self, TagNameError> {
        let before = TagNames::of(config);
        let mut after = before.clone();
        after.edit(&edit, all)?;
        after.clone().put_in(config);
        Ok(Self {
            before,
            after,
            edit,
        })
    }

    /// 撤销、重做这一次；之后别的改动留着。
    pub(crate) fn replay(&self, direction: HistoryDirection, config: &mut UserConfig) {
        let mut names = TagNames::of(config);
        match direction {
            HistoryDirection::Undo => names.replay(&self.after, &self.before),
            HistoryDirection::Redo => names.replay(&self.before, &self.after),
        }
        names.put_in(config);
    }

    pub(crate) fn edit(&self) -> &TagBranchEdit {
        &self.edit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(name: &str) -> TagName {
        TagName::parse(name).unwrap()
    }

    fn tag(text: &str, color: TagColor) -> Tag {
        Tag {
            name: name(text),
            color,
        }
    }

    fn config(order: &[&str], smart_folders: &[&str]) -> UserConfig {
        let mut config = crate::config::default_user_config();
        config.tag_list = TagList::default();
        config
            .sidebar_order
            .set_tags(order.iter().map(|key| (*key).to_owned()).collect());
        config.smart_folders = smart_folders
            .iter()
            .map(|&query| query.to_owned())
            .collect();
        config
    }

    /// 清单、先后、智能文件夹一起换；撤销时一起回来，之后排的先后、加的智能文件夹还在。
    #[test]
    fn a_renamed_tag_keeps_its_place_and_its_smart_folders_and_can_be_taken_back() {
        let all = [tag("工作/发票", TagColor::Red), tag("生活", TagColor::Blue)];
        let mut config = config(
            &["工作", "工作/发票", "生活"],
            &["会议 标签:工作/发票,生活", "工作"],
        );
        let edit = TagBranchEdit::Rename {
            branch: TagBranch {
                name: name("工作"),
                color: None,
            },
            to: name("公司"),
        };
        let change = TagNamesChange::make(edit, &all, &mut config).unwrap();
        assert_eq!(config.sidebar_order.tags(), ["公司", "公司/发票", "生活"]);
        assert_eq!(config.smart_folders, ["会议 标签:公司/发票,生活", "工作"]);

        config.smart_folders.push("标签:生活".to_owned());
        change.replay(HistoryDirection::Undo, &mut config);
        assert_eq!(config.sidebar_order.tags(), ["工作", "工作/发票", "生活"]);
        assert_eq!(
            config.smart_folders,
            ["会议 标签:工作/发票,生活", "工作", "标签:生活"]
        );
        change.replay(HistoryDirection::Redo, &mut config);
        assert_eq!(config.sidebar_order.tags(), ["公司", "公司/发票", "生活"]);
    }

    /// 只改了其中一种颜色：另一种还叫这个名字，它的位置和找它的智能文件夹照旧。
    #[test]
    fn renaming_one_color_leaves_the_other_color_of_the_name_where_it_was() {
        let all = [tag("工作", TagColor::Red), tag("工作", TagColor::Blue)];
        let mut config = config(&["工作", "生活"], &["标签:工作"]);
        let edit = TagBranchEdit::Rename {
            branch: TagBranch {
                name: name("工作"),
                color: Some(TagColor::Blue),
            },
            to: name("公司"),
        };
        TagNamesChange::make(edit, &all, &mut config).unwrap();
        assert_eq!(config.sidebar_order.tags(), ["工作", "公司", "生活"]);
        assert_eq!(config.smart_folders, ["标签:工作"]);
    }
}
