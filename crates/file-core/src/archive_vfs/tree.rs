//! 归档成员树：把扁平的成员列表合成可按目录逐级查询的树。
//!
//! 大量 zip 不写入显式目录条目，中间目录必须在此合成；同时这里
//! 承担 zip-slip 防护（拒绝绝对路径与 `..` 段成员）与「智能解压」
//! 所需的单根判定。树本身保持 UI 无关，只输出纯数据。

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::{archive_listing::ArchiveListingEntry, FileKind};

/// 树中一个成员节点的纯数据视图。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ArchiveMemberInfo {
    pub(crate) kind: FileKind,
    pub(crate) len: u64,
    pub(crate) modified: Option<SystemTime>,
}

#[derive(Debug, Default)]
struct ArchiveMemberNode {
    info: Option<ArchiveMemberInfo>,
    /// 列目录工具打印的原样路径，解出这个成员时按它找；只有列出过的条目才有。
    stored_path: Option<Vec<u8>>,
    /// 上面各层的存名不能拿来找，见 [`ArchiveListingEntry::splits_at_backslashes`]。
    found_only_by_whole_path: bool,
    children: BTreeMap<OsString, ArchiveMemberNode>,
}

/// 选中的一项（文件，或文件夹连同里面的）要交给解压工具的名字。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PickedMember {
    /// 显示用的包内路径。
    pub(crate) path: PathBuf,
    /// 包里原样存的路径。文件夹只给它自己那一个，工具连里面的一起解。
    pub(crate) stored: Vec<Vec<u8>>,
    pub(crate) files: usize,
    pub(crate) bytes: u64,
}

impl ArchiveMemberNode {
    /// 自己和下面每一项的存名，都截到自己这一层；`depth` 是这一项在自己下面几层。
    fn collect_picked(
        &self,
        depth: usize,
        stored: &mut BTreeSet<Vec<u8>>,
        totals: &mut (usize, u64),
    ) {
        if let Some(own) = &self.stored_path {
            let levels = match self.found_only_by_whole_path {
                true => 0,
                false => depth,
            };
            stored.insert(stored_ancestor(own, levels).to_vec());
        }
        if let Some(info) = self.info.as_ref().filter(|_| !self.is_directory()) {
            totals.0 += 1;
            totals.1 = totals.1.saturating_add(info.len);
        }
        for child in self.children.values() {
            child.collect_picked(depth + 1, stored, totals);
        }
    }

    fn is_directory(&self) -> bool {
        !self.children.is_empty()
            || self
                .info
                .as_ref()
                .is_some_and(|info| info.kind == FileKind::Directory)
    }
}

/// 成员路径 → 目录树的合成结果。
#[derive(Debug, Default)]
pub(crate) struct ArchiveMemberTree {
    root: ArchiveMemberNode,
    /// 有的文件存了不止一份（往 tar 后面追加的、zip 里重复写的），后来的算数。
    pub(crate) replaces_own_files: bool,
}

impl ArchiveMemberTree {
    /// 由成员列表构建树。`.` 段被忽略，绝对路径与含 `..` 段的成员被整体拒绝（zip-slip 防护）。
    pub(crate) fn build(members: impl IntoIterator<Item = ArchiveListingEntry>) -> Self {
        let mut tree = Self::default();
        for member in members {
            if let Some(segments) = normalized_member_segments(&member.path) {
                tree.insert_member(segments, member);
            }
        }
        tree
    }

    fn insert_member(&mut self, segments: Vec<OsString>, member: ArchiveListingEntry) {
        let mut node = &mut self.root;
        for segment in &segments {
            node = node.children.entry(segment.clone()).or_default();
        }
        // 同名冲突容忍：纯文件节点可被后续成员补充/覆盖；已是聚合
        // 目录的节点（先前作为中间段出现过）不接受文件信息。
        let is_aggregate_directory = !node.children.is_empty();
        if member.kind == FileKind::Directory || !is_aggregate_directory {
            self.replaces_own_files |= node.info.is_some() && !node.is_directory();
            node.info = Some(ArchiveMemberInfo {
                kind: member.kind,
                len: member.len,
                modified: member.modified,
            });
            node.found_only_by_whole_path = member.splits_at_backslashes();
            node.stored_path = Some(member.stored_path);
        }
    }

    /// 查询最内层归档内的相对路径节点；空路径即包根。
    fn lookup(&self, inner: &Path) -> Option<&ArchiveMemberNode> {
        let mut node = &self.root;
        for segment in inner.iter() {
            node = node.children.get(segment)?;
        }
        Some(node)
    }

    /// 列出目录节点的子项。隐藏过滤交给目录发现边界（与真实目录
    /// 共用 `is_hidden_name` 权威），树保持全量。
    pub(crate) fn children_of(&self, inner: &Path) -> Option<Vec<(OsString, ArchiveMemberInfo)>> {
        let node = self.lookup(inner)?;
        if !node.is_directory() {
            return None;
        }
        Some(
            node.children
                .iter()
                .map(|(name, child)| {
                    // 曾作为文件条目、后来又出现子项的节点按目录呈现：
                    // 聚合子项的事实优先于早先的文件条目声明。
                    let directory_fallback = ArchiveMemberInfo {
                        kind: FileKind::Directory,
                        len: 0,
                        modified: None,
                    };
                    let info = if child.children.is_empty() {
                        child.info.clone().unwrap_or(directory_fallback)
                    } else {
                        directory_fallback
                    };
                    (name.clone(), info)
                })
                .collect(),
        )
    }

    /// 智能解压的单根判定：根下恰有一个子项（文件夹或文件）→ 返回其名称。
    /// 多个顶层条目、空包返回 `None`。
    pub(crate) fn single_root_name(&self) -> Option<&OsString> {
        if self.root.children.len() != 1 {
            return None;
        }
        self.root.children.keys().next()
    }

    /// 选中 `inner_member` 要解什么；没有这个成员返回 `None`。
    pub(crate) fn pick(&self, inner_member: &Path) -> Option<PickedMember> {
        let mut stored = BTreeSet::new();
        let mut totals = (0, 0);
        self.lookup(inner_member)?
            .collect_picked(0, &mut stored, &mut totals);
        let (files, bytes) = totals;
        Some(PickedMember {
            path: inner_member.to_path_buf(),
            stored: stored.into_iter().collect(),
            files,
            bytes,
        })
    }

    /// 包根下面的每一项。
    pub(crate) fn root_names(&self) -> impl Iterator<Item = &OsString> {
        self.root.children.keys()
    }

    /// 单个文件成员在包里原样存的路径（打开包内文件、物化嵌套压缩包用）；是目录或不存在为 None。
    /// 叶子上的文件条目才解得出来；同名又有子项的节点按目录对待。
    pub(crate) fn stored_file(&self, inner_member: &Path) -> Option<&[u8]> {
        let node = self.lookup(inner_member)?;
        if node.is_directory() {
            return None;
        }
        node.stored_path.as_deref()
    }
}

/// `stored` 往上 `levels` 层那个文件夹的存名。
fn stored_ancestor(stored: &[u8], levels: usize) -> &[u8] {
    let whole = trim_separators(stored);
    let mut ancestor = whole;
    for _ in 0..levels {
        let Some(separator) = ancestor.iter().rposition(|byte| *byte == b'/') else {
            return whole;
        };
        let (above, name) = ancestor.split_at(separator);
        if name == b"/." {
            return whole;
        }
        ancestor = trim_separators(above);
    }
    ancestor
}

fn trim_separators(stored: &[u8]) -> &[u8] {
    let end = stored
        .iter()
        .rposition(|byte| *byte != b'/')
        .map_or(stored.len(), |last| last + 1);
    &stored[..end]
}

/// 成员路径 → 规范化段序列。返回 `None` 表示该成员必须被拒绝。
pub(crate) fn normalized_member_segments(raw_path: &str) -> Option<Vec<OsString>> {
    if member_path_escapes(raw_path) {
        return None;
    }
    let segments = raw_path
        .split('/')
        .filter(|segment| !matches!(*segment, "" | "."))
        .map(OsString::from)
        .collect::<Vec<_>>();
    (!segments.is_empty()).then_some(segments)
}

/// 成员路径是绝对路径或带 `..` 段：树里不收它，解压工具却会去掉前缀把它写进解压目录。
pub(super) fn member_path_escapes(raw_path: &str) -> bool {
    raw_path.starts_with('/') || raw_path.split('/').any(|segment| segment == "..")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive_listing::ArchiveListingEntry;

    fn member(path: &str, kind: FileKind, len: u64) -> ArchiveListingEntry {
        ArchiveListingEntry {
            path: path.to_owned(),
            stored_path: path.as_bytes().to_vec(),
            kind,
            len,
            modified: None,
        }
    }

    fn child_names(tree: &ArchiveMemberTree, inner: &str) -> Vec<String> {
        tree.children_of(Path::new(inner))
            .unwrap()
            .into_iter()
            .map(|(name, _)| name.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn implicit_directories_are_synthesized() {
        let tree = ArchiveMemberTree::build([member("a/b/c.txt", FileKind::File, 3)]);

        assert_eq!(child_names(&tree, ""), vec!["a"]);
        assert_eq!(child_names(&tree, "a"), vec!["b"]);
        assert_eq!(child_names(&tree, "a/b"), vec!["c.txt"]);
        assert!(tree.children_of(Path::new("a/b/c.txt")).is_none());
    }

    #[test]
    fn absolute_and_dotdot_members_are_rejected() {
        let tree = ArchiveMemberTree::build([
            member("/etc/passwd", FileKind::File, 10),
            member("ok/../evil.txt", FileKind::File, 10),
            member("safe.txt", FileKind::File, 1),
        ]);

        assert_eq!(child_names(&tree, ""), vec!["safe.txt"]);
    }

    #[test]
    fn dot_segments_are_left_out() {
        let tree = ArchiveMemberTree::build([member("./docs/./readme.md", FileKind::File, 5)]);

        assert_eq!(child_names(&tree, ""), vec!["docs"]);
        assert_eq!(child_names(&tree, "docs"), vec!["readme.md"]);
    }

    fn picked(tree: &ArchiveMemberTree, path: &str) -> Vec<String> {
        let picked = tree.pick(Path::new(path)).unwrap();
        picked
            .stored
            .into_iter()
            .map(|stored| String::from_utf8(stored).unwrap())
            .collect()
    }

    #[test]
    fn a_picked_folder_is_named_once_as_the_archive_stores_it() {
        let tree = ArchiveMemberTree::build([
            member("./docs/", FileKind::Directory, 0),
            member("./docs/a.txt", FileKind::File, 3),
            member("./docs/deep/b.txt", FileKind::File, 4),
            member("./docs/empty/", FileKind::Directory, 0),
        ]);

        assert_eq!(picked(&tree, "docs"), ["./docs"]);
        assert_eq!(picked(&tree, "docs/deep"), ["./docs/deep"]);
        assert_eq!(picked(&tree, "docs/a.txt"), ["./docs/a.txt"]);
        assert_eq!(picked(&tree, "docs/empty"), ["./docs/empty"]);
        let docs = tree.pick(Path::new("docs")).unwrap();
        assert_eq!((docs.files, docs.bytes), (2, 7));
        assert!(tree.pick(Path::new("missing")).is_none());
    }

    /// 解压工具不把 `\` 分的层当文件夹：给文件夹名什么也解不出来。
    #[test]
    fn folders_separated_by_backslashes_are_picked_file_by_file() {
        let stored_as = |stored: &str| ArchiveListingEntry {
            stored_path: stored.as_bytes().to_vec(),
            ..member(&stored.replace('\\', "/"), FileKind::File, 1)
        };
        let tree = ArchiveMemberTree::build(["docs\\a.txt", "docs\\deep/b.txt"].map(stored_as));

        assert_eq!(picked(&tree, "docs"), ["docs\\a.txt", "docs\\deep/b.txt"]);
        assert_eq!(picked(&tree, "docs/deep"), ["docs\\deep/b.txt"]);
    }

    #[test]
    fn single_root_is_detected_only_for_lone_directory() {
        let single = ArchiveMemberTree::build([
            member("root/", FileKind::Directory, 0),
            member("root/a.txt", FileKind::File, 1),
            member("root/sub/b.txt", FileKind::File, 1),
        ]);
        assert_eq!(
            single.single_root_name().map(OsString::as_os_str),
            Some(OsString::from("root").as_os_str())
        );

        let scattered = ArchiveMemberTree::build([
            member("a.txt", FileKind::File, 1),
            member("dir/", FileKind::Directory, 0),
            member("dir/b.txt", FileKind::File, 1),
        ]);
        assert_eq!(scattered.single_root_name(), None);

        let empty = ArchiveMemberTree::build([]);
        assert_eq!(empty.single_root_name(), None);
    }

    #[test]
    fn file_kind_reported_for_leaf_and_directory_for_inner_nodes() {
        let tree = ArchiveMemberTree::build([
            member("a/b/c.txt", FileKind::File, 7),
            member("a/top.md", FileKind::File, 2),
        ]);

        let children = tree.children_of(Path::new("a")).unwrap();
        let c_info = children
            .iter()
            .find(|(name, _)| name == "b")
            .map(|(_, info)| info.clone())
            .unwrap();
        assert_eq!(c_info.kind, FileKind::Directory);
        let top_info = children
            .iter()
            .find(|(name, _)| name == "top.md")
            .map(|(_, info)| info.clone())
            .unwrap();
        assert_eq!(top_info.kind, FileKind::File);
        assert_eq!(top_info.len, 2);
    }
}
