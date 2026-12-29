//! 盘卸不下来时，谁还在用它：开着上面的文件，或者停在上面的文件夹里。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// 用着 `folders` 里面东西的程序的名字。别人的进程看不到，系统不让读。
pub(crate) async fn programs_using(folders: Vec<PathBuf>) -> Vec<String> {
    tokio::task::spawn_blocking(move || {
        let processes = std::fs::read_dir("/proc").into_iter().flatten().flatten();
        let names: BTreeSet<String> = processes
            .filter(|process| is_using(&process.path(), &folders))
            .filter_map(|process| std::fs::read_to_string(process.path().join("comm")).ok())
            .map(|name| name.trim_end().to_owned())
            .collect();
        names.into_iter().collect()
    })
    .await
    .expect("看进程的线程不会崩")
}

/// `process` 是 `/proc/<编号>`；读不了的（别人的、刚退出的、`/proc` 里不是进程的）都不算。
fn is_using(process: &Path, folders: &[PathBuf]) -> bool {
    let open_files = std::fs::read_dir(process.join("fd"));
    let open_files = open_files.into_iter().flatten().flatten();
    [process.join("cwd"), process.join("exe")]
        .into_iter()
        .chain(open_files.map(|file| file.path()))
        .filter_map(|link| std::fs::read_link(link).ok())
        .any(|used| folders.iter().any(|folder| used.starts_with(folder)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_program_with_an_open_file_or_standing_in_the_folder_is_named() {
        let directory = tempfile::tempdir().unwrap();
        let folder = directory.path().canonicalize().unwrap();
        assert!(programs_using(vec![folder.clone()]).await.is_empty());

        let mut shell = std::process::Command::new("sleep")
            .arg("60")
            .current_dir(&folder)
            .spawn()
            .unwrap();
        let standing = programs_using(vec![folder.clone()]).await;
        shell.kill().unwrap();
        shell.wait().unwrap();
        assert_eq!(standing, ["sleep"]);

        let _open = std::fs::File::create(folder.join("notes.txt")).unwrap();
        let own_name = std::fs::read_to_string("/proc/self/comm").unwrap();
        let reading = programs_using(vec![folder]).await;
        assert!(reading.iter().any(|name| name == own_name.trim_end()));
    }
}
