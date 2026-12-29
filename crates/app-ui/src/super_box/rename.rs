//! 改名模式（`r:`）：对选中的项。打的字是新名字，也是模板：`{n}` 是序号（从 1 起，几十项时补成
//! 两位），`{name}` `{stem}` `{ext}` 是原来的名字、主名、扩展名（文件夹没有扩展名），和批量改名里一样。
//! 一项时直接写新名字就行。只看字和调用方给的“这里已经有哪些名字”，不读盘。

use std::collections::HashSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use file_core::{validate_entry_name, DirectoryEntry};

use crate::model::{fill_name_template, split_file_name, OperationTargets};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Renamed {
    pub(crate) from: PathBuf,
    pub(crate) to: PathBuf,
}

/// 选中的项按模板改成什么；名字不变的不算。都不变、名字不能用、改完重名、和这里别的项撞名时是给
/// 用户看的原因。`folder` 是当前文件夹：只改它里面的项，撞名也只按它判断。
pub(crate) fn plan_renames(
    template: &str,
    items: &OperationTargets,
    folder: Option<&Path>,
    taken: &dyn Fn(&str) -> bool,
) -> Result<Vec<Renamed>, String> {
    if items.is_empty() {
        return Err(tr!("Select the items to rename first"));
    }
    let inside = |folder: &&Path| {
        let mut items = items.entries();
        items.all(|item| item.path().parent() == Some(*folder))
    };
    let Some(folder) = folder.filter(inside) else {
        return Err(tr!("Only items in the current folder can be renamed here"));
    };
    let width = items.len().to_string().len();
    let old_names: HashSet<&OsStr> = items.entries().map(DirectoryEntry::name).collect();
    let mut new_names = HashSet::with_capacity(items.len());
    let mut renamed = Vec::new();
    for (index, item) in items.entries().enumerate() {
        let name = expand(template.trim(), item, index + 1, width);
        if validate_entry_name(name.as_ref()).is_err() {
            return Err(tr!("“%1” cannot be used as a name", name));
        }
        if new_names.contains(&name) {
            return Err(tr!("Two items would both be named “%1”", name));
        }
        if item.name() != name.as_str() {
            // 占着这个名字的自己也要改走，就不算占着。
            if taken(&name) && !old_names.contains(OsStr::new(&name)) {
                return Err(tr!("There is already an item named “%1” here", name));
            }
            renamed.push(Renamed {
                from: item.path().to_path_buf(),
                to: folder.join(&name),
            });
        }
        new_names.insert(name);
    }
    if renamed.is_empty() {
        return Err(tr!("The names stay the same"));
    }
    Ok(renamed)
}

fn expand(template: &str, item: &DirectoryEntry, number: usize, width: usize) -> String {
    let name = item.name().to_string_lossy();
    let (stem, extension) = split_file_name(&name, item.kind().into());
    fill_name_template(template, |token| {
        Some(match token {
            "n" => format!("{number:0width$}"),
            "name" => name.to_string(),
            "stem" => stem.to_owned(),
            "ext" => extension.unwrap_or_default().to_owned(),
            _ => return None,
        })
    })
}

#[cfg(test)]
mod tests {
    use file_core::{EntryMetadata, FileKind};

    use super::*;

    /// `/w` 里选中的几个，名字末尾写 `/` 的是文件夹。
    fn here(names: &[&str]) -> OperationTargets {
        let entry = |name: &&str| {
            let (name, kind) = match name.strip_suffix('/') {
                Some(name) => (name, FileKind::Directory),
                None => (*name, FileKind::File),
            };
            let path = Path::new("/w").join(name);
            DirectoryEntry::new(path, kind, EntryMetadata::default(), false)
        };
        OperationTargets::all_of(&names.iter().map(entry).collect())
    }

    fn plan(template: &str, names: &[&str], existing: &[&str]) -> Result<Vec<Renamed>, String> {
        let taken = |name: &str| existing.contains(&name);
        plan_renames(template, &here(names), Some(Path::new("/w")), &taken)
    }

    fn targets(renamed: Vec<Renamed>) -> Vec<String> {
        renamed
            .into_iter()
            .map(|renamed| {
                renamed
                    .to
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect()
    }

    #[test]
    fn one_item_gets_the_new_name_and_several_follow_the_template() {
        assert_eq!(
            targets(plan("报告.pdf", &["a.pdf"], &[]).unwrap()),
            ["报告.pdf"]
        );
        let twelve: Vec<String> = (1..=12).map(|index| format!("img{index}.JPG")).collect();
        let twelve: Vec<&str> = twelve.iter().map(String::as_str).collect();
        let renamed = targets(plan("照片-{n}.{ext}", &twelve, &[]).unwrap());
        assert_eq!(renamed[0], "照片-01.JPG");
        assert_eq!(renamed[11], "照片-12.JPG");
        assert_eq!(
            targets(plan("{stem}-旧.{ext}", &["a.tar.gz"], &[]).unwrap()),
            ["a.tar-旧.gz"]
        );
    }

    /// 文件夹没有扩展名，点后面也是名字；没有扩展名的不留一个光秃秃的点。
    #[test]
    fn what_has_no_extension_gets_no_bare_dot() {
        assert_eq!(
            targets(plan("{stem}-旧.{ext}", &["v1.2 备份/", "README", "{n}.txt"], &[]).unwrap()),
            ["v1.2 备份-旧", "README-旧", "{n}-旧.txt"]
        );
    }

    /// 全选十万个，每打一个字也只过一遍。
    #[test]
    #[ignore = "量快慢时手动跑"]
    fn planning_many_renames_costs() {
        let names: Vec<String> = (0..100_000).map(|index| format!("{index}.txt")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let items = here(&names);
        let began = std::time::Instant::now();
        let folder = Some(Path::new("/w"));
        let planned = plan_renames("照片-{n}.{ext}", &items, folder, &|_| false).unwrap();
        eprintln!("{} 个 {:?}", planned.len(), began.elapsed());
    }

    #[test]
    fn clashing_unusable_or_unchanged_names_are_refused() {
        assert!(plan("同名.txt", &["a.txt", "b.txt"], &[])
            .unwrap_err()
            .contains("同名.txt"));
        assert!(plan("b.txt", &["a.txt"], &["a.txt", "b.txt"])
            .unwrap_err()
            .contains("b.txt"));
        // 换着改（a ↔ 用 b 的名字，b 自己也改走）不算撞。
        assert_eq!(
            targets(plan("{n}.txt", &["2.txt", "1.txt"], &["1.txt", "2.txt"]).unwrap()),
            ["1.txt", "2.txt"]
        );
        assert!(plan("a/b", &["a.txt"], &[]).is_err());
        assert!(
            plan("a.txt", &["a.txt"], &["a.txt"]).is_err(),
            "nothing changes"
        );
        let taken = |_: &str| false;
        assert!(plan_renames("x", &here(&[]), Some(Path::new("/w")), &taken).is_err());
        assert!(plan_renames("x", &here(&["a"]), Some(Path::new("/other")), &taken).is_err());
    }
}
