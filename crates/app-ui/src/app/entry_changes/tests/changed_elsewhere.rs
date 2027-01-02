//! 别的程序乱改正开着的文件夹：新建、改名、换成别的种类、整个文件夹拿走又放回，同时界面上在展开、刷新、换排序、
//! 换视图、分屏、开关标签、收放文件夹树。停下来以后，看得见的每份列表和文件夹树都和盘上的一样。

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use file_core::{FileKind, ResolvedEntryChange};
use futures::StreamExt;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::FileBrowser;
use crate::app::folder_tree::FolderTreeMessage;
use crate::app::runtime::directory_watch_subscription;
use crate::folder_tree::Expander;
use crate::model::{
    BrowserTab, BrowserViewMode, DirectoryEntrySnapshot, ListColumnKind, Message, NavigationMode,
};
use crate::right_dock::DockPanel;
use crate::task::{Action, Task};

/// 监听的合并窗口再加上重读：这么久没有新消息、也没有在跑的事，就是停下来了。
const QUIET: Duration = Duration::from_millis(700);

/// 没了的文件夹隔一秒才看它回来没有：对不上的再等等。
const LONGEST_WAIT: Duration = Duration::from_secs(4);

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % sides
    }

    fn pick<'a, T>(&mut self, from: &'a [T]) -> &'a T {
        &from[self.roll(from.len())]
    }
}

/// 外壳：任务、监听各自在后台跑，消息一条条交回来。
struct Shell {
    browser: FileBrowser,
    sender: mpsc::UnboundedSender<Message>,
    messages: mpsc::UnboundedReceiver<Message>,
    running: Arc<AtomicUsize>,
    watches: HashMap<u64, JoinHandle<()>>,
}

impl Shell {
    fn new(home: &Path) -> Self {
        let (sender, messages) = mpsc::unbounded_channel();
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        browser.show_folders_in(BrowserViewMode::List);
        browser.home_dir = home.to_path_buf();
        browser.right_dock.open(DockPanel::FolderTree);
        Self {
            browser,
            sender,
            messages,
            running: Arc::default(),
            watches: HashMap::new(),
        }
    }

    fn run(&mut self, task: Task<Message>) {
        if let Some(mut stream) = task.into_stream() {
            let (sender, running) = (self.sender.clone(), Arc::clone(&self.running));
            running.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                while let Some(action) = stream.next().await {
                    if let Action::Output(message) = action {
                        let _ = sender.send(message);
                    }
                }
                running.fetch_sub(1, Ordering::SeqCst);
            });
        }
        let mut wanted = HashMap::new();
        for directory in self.browser.watched_directories() {
            for (identity, start) in directory_watch_subscription(directory, true).into_streams() {
                let watch = self.watches.remove(&identity).unwrap_or_else(|| {
                    let (sender, mut stream) = (self.sender.clone(), start());
                    tokio::spawn(async move {
                        while let Some(message) = stream.next().await {
                            let _ = sender.send(message);
                        }
                    })
                });
                wanted.insert(identity, watch);
            }
        }
        for (_, watch) in std::mem::replace(&mut self.watches, wanted) {
            watch.abort();
        }
    }

    fn send(&mut self, message: Message) {
        let task = self.browser.update(message);
        self.run(task);
    }

    fn shown_tabs(&self) -> impl Iterator<Item = &BrowserTab> {
        let panes = self.browser.pane_layout.visible_pane_ids();
        panes.into_iter().map(|pane| self.browser.pane_tab(pane))
    }

    /// 收消息，直到 `quiet` 这么久没有新的。
    async fn listen(&mut self, quiet: Duration) {
        while let Ok(Some(message)) = tokio::time::timeout(quiet, self.messages.recv()).await {
            self.send(message);
        }
    }

    async fn settle(&mut self) {
        loop {
            self.listen(QUIET).await;
            if self.running.load(Ordering::SeqCst) == 0 {
                return;
            }
        }
    }
}

impl Shell {
    /// 界面上的和盘上哪里不一样；一样就是空的。
    fn differences(&self) -> Vec<String> {
        let hidden = self.browser.options.include_hidden;
        let mut wrong = Vec::new();
        let tree = self.browser.folder_tree.as_ref().unwrap();
        let rows = tree.rows();
        let unfolded = rows
            .iter()
            .filter(|row| row.expander != Expander::Collapsed);
        for folder in std::iter::once(tree.root()).chain(unfolded.map(|row| row.path)) {
            let in_tree = rows.iter().filter(|row| row.path.parent() == Some(folder));
            let in_tree: Vec<_> = in_tree.map(|row| row.name.to_owned()).collect();
            let folders = on_disk(folder, hidden).into_iter();
            let folders = folders.filter(|(_, (is_folder, _))| *is_folder);
            let folders: Vec<_> = folders.map(|(name, _)| name).collect();
            if in_tree != folders {
                wrong.push(format!(
                    "树里的 {folder:?} 是 {in_tree:?}，盘上 {folders:?}"
                ));
            }
        }
        for tab in self.shown_tabs() {
            let shown = shown(tab);
            let mut open = vec![(shown, &tab.entries)];
            for (folder, expanded) in &tab.expanded_directories {
                let mut between = folder
                    .ancestors()
                    .skip(1)
                    .take_while(|above| *above != shown);
                // 外层收着的：里面的行不显示，大小等看得见了再补。
                if between.all(|above| tab.expanded_directories.contains_key(above)) {
                    open.push((folder, &expanded.entries));
                }
            }
            for (folder, entries) in open {
                let (mut listed, mut on_disk) = (listed(entries), on_disk(folder, hidden));
                if tab.view_mode() != BrowserViewMode::List {
                    (listed, on_disk) = (without_sizes(listed), without_sizes(on_disk));
                }
                if !folder.is_dir() || listed != on_disk {
                    wrong.push(format!("{folder:?} 列着 {listed:?}，盘上 {on_disk:?}"));
                }
            }
            let in_columns = tab.view_mode() == BrowserViewMode::Columns;
            let deepest = tab.deepest_open_column_directory.as_ref();
            let deepest = deepest.filter(|deepest| in_columns && *deepest != shown);
            if let Some(gone) = deepest.filter(|open| !tab.expanded_directories.contains_key(*open))
            {
                wrong.push(format!("最后一栏 {gone:?} 没有开着"));
            }
        }
        wrong
    }
}

fn shown(tab: &BrowserTab) -> &Path {
    tab.current_directory().expect("一直在文件夹里")
}

/// 一项的名字、是不是文件夹、文件多大（列表视图才要，别的视图不去问）。
type Listed = BTreeMap<String, (bool, u64)>;

/// 已经没了的是空的。
fn on_disk(directory: &Path, include_hidden: bool) -> Listed {
    let entries = fs::read_dir(directory).into_iter().flatten().map(|entry| {
        let entry = entry.unwrap();
        let metadata = entry.metadata().unwrap();
        let size = if metadata.is_dir() { 0 } else { metadata.len() };
        let name = entry.file_name().into_string().unwrap();
        (name, (metadata.is_dir(), size))
    });
    let shown = |name: &str| include_hidden || !name.starts_with('.');
    entries.filter(|(name, _)| shown(name)).collect()
}

fn without_sizes(listed: Listed) -> Listed {
    let names = listed.into_iter();
    names
        .map(|(name, (is_folder, _))| (name, (is_folder, 0)))
        .collect()
}

fn listed(entries: &DirectoryEntrySnapshot) -> Listed {
    let entries = entries.iter().map(|entry| {
        let is_folder = entry.kind() == FileKind::Directory;
        let size = if is_folder { 0 } else { entry.metadata().len };
        let name = entry.name().to_string_lossy().into_owned();
        (name, (is_folder, size))
    });
    entries.collect()
}

fn change_the_disk(dice: &mut Dice, folders: &[PathBuf], round: usize) -> String {
    let names = ["a", "b", "c", "sub", ".part", "d.txt"];
    let path = |dice: &mut Dice| dice.pick(folders).join(dice.pick(&names));
    let target = path(dice);
    match dice.roll(8) {
        0 | 1 => {
            let _ = fs::write(&target, "x".repeat(round));
            format!("写 {target:?}")
        }
        2 => {
            let _ = fs::create_dir(&target);
            format!("建文件夹 {target:?}")
        }
        3 => {
            let _ = fs::remove_file(&target);
            format!("删 {target:?}")
        }
        4 => {
            let _ = fs::remove_dir_all(&target);
            format!("删文件夹 {target:?}")
        }
        5 | 6 => {
            let from = path(dice);
            let moved = fs::rename(&from, &target).is_ok();
            format!("改名 {from:?} → {target:?} {moved}")
        }
        _ => {
            let part = target.with_file_name(".part");
            let _ = fs::write(&part, "y".repeat(round));
            let _ = fs::rename(&part, &target);
            format!("先写临时名再换成 {target:?}")
        }
    }
}

async fn play(seed: u64, rounds: usize) {
    let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path().canonicalize().unwrap().join("root");
    let folders = [
        root.clone(),
        root.join("sub"),
        root.join("sub/sub"),
        root.join("a"),
    ];
    fs::create_dir_all(&folders[2]).unwrap();
    fs::create_dir_all(&folders[3]).unwrap();
    let mut shell = Shell::new(root.parent().unwrap());
    let opened = shell
        .browser
        .navigate_to(root.clone(), NavigationMode::RecordHistory);
    shell.run(opened);
    let mut did = Vec::new();
    for round in 1..=rounds {
        for _ in 0..1 + dice.roll(10) {
            let pane = shell.browser.active_pane_id();
            let did_what = match dice.roll(20) {
                0 | 1 => {
                    let folder = dice.pick(&folders[1..]).clone();
                    let tab = shell.browser.tab();
                    if folder.is_dir() && folder != shown(tab) && folder.starts_with(shown(tab)) {
                        match tab.view_mode() {
                            BrowserViewMode::Columns => {
                                let opened =
                                    shell.browser.open_column_for_directory(folder.clone());
                                shell.run(opened);
                            }
                            _ => shell.send(Message::ListDirectoryToggled(pane, folder.clone())),
                        }
                    }
                    format!("展开、收起 {folder:?}")
                }
                12 | 13 => {
                    let list_or_columns = [BrowserViewMode::List, BrowserViewMode::Columns];
                    let view = *dice.pick(&list_or_columns);
                    let turned = shell.browser.select_browser_view_mode(pane, view);
                    shell.run(turned);
                    format!("换成 {view:?}")
                }
                14 => {
                    let split = shell.browser.toggle_split_view();
                    shell.run(split);
                    "分屏、合上".to_owned()
                }
                15 => {
                    let other = shell.browser.focus_other_pane();
                    shell.run(other);
                    "换到另一侧".to_owned()
                }
                16 => {
                    let folder = dice.pick(&folders).clone();
                    let opened = shell.browser.open_directory_in_new_tab(folder.clone());
                    shell.run(opened);
                    format!("新标签 {folder:?}")
                }
                18 | 19 => {
                    let folder = dice.pick(&folders).clone();
                    let rows = shell
                        .browser
                        .folder_tree
                        .iter()
                        .flat_map(|tree| tree.rows());
                    if rows.into_iter().any(|row| row.path == folder) {
                        let pressed = FolderTreeMessage::ExpanderPressed(folder.clone());
                        shell.send(Message::FolderTree(pressed));
                    }
                    format!("树里展开、收起 {folder:?}")
                }
                17 => {
                    let tabs = shell.browser.pane().tabs.iter().map(|tab| tab.id);
                    let tab = *dice.pick(&tabs.collect::<Vec<_>>());
                    let turned = match dice.roll(2) {
                        0 => shell.browser.select_tab(tab),
                        _ => shell.browser.close_tab(tab),
                    };
                    shell.run(turned);
                    "换、关标签".to_owned()
                }
                2 => {
                    let reload = shell.browser.reload_pane(pane);
                    shell.run(reload);
                    "刷新".to_owned()
                }
                3 => {
                    let column = *dice.pick(&[ListColumnKind::Size, ListColumnKind::Name]);
                    let sort = shell.browser.select_list_sort_column(pane, column);
                    shell.run(sort);
                    format!("按 {column:?} 排")
                }
                4 => {
                    let toggled = shell.browser.toggle_show_hidden_files();
                    shell.run(toggled);
                    "显示、不显示隐藏的".to_owned()
                }
                5 => {
                    let folder = dice.pick(&folders).clone();
                    let mode = NavigationMode::RecordHistory;
                    let entered = shell.browser.navigate_to(folder.clone(), mode);
                    shell.run(entered);
                    format!("去 {folder:?}")
                }
                6 => {
                    let aside = root.with_file_name("aside");
                    let (from, to) = match root.exists() {
                        true => (&root, &aside),
                        false => (&aside, &root),
                    };
                    let moved = fs::rename(from, to).is_ok();
                    format!("改名 {from:?} → {to:?} {moved}")
                }
                _ => change_the_disk(&mut dice, &folders, round),
            };
            did.push(did_what);
            let pause = Duration::from_millis([0, 0, 5, 60, 300][dice.roll(5)]);
            shell.listen(pause).await;
        }
        did.push("——停下来".to_owned());
        let stopped = Instant::now();
        loop {
            shell.settle().await;
            let wrong = shell.differences();
            if wrong.is_empty() {
                break;
            }
            assert!(
                stopped.elapsed() < LONGEST_WAIT,
                "CHANGED_ELSEWHERE_SEED={seed} 第 {round} 轮\n{}\n{}",
                did[did.len().saturating_sub(25)..].join("\n"),
                wrong.join("\n"),
            );
        }
    }
}

/// 平时过一组；`CHANGED_ELSEWHERE_SECONDS=60` 连着过这么久，`CHANGED_ELSEWHERE_SEED` 从第几组起。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_lists_match_the_disk_after_other_programs_change_it() {
    let asked = |name: &str| {
        std::env::var(name)
            .ok()
            .map(|given| given.parse().expect("整数"))
    };
    let lasting = Duration::from_secs(asked("CHANGED_ELSEWHERE_SECONDS").unwrap_or(0));
    let mut seed: u64 = asked("CHANGED_ELSEWHERE_SEED").unwrap_or(1);
    let started = Instant::now();
    loop {
        play(seed, 5).await;
        seed += 1;
        if started.elapsed() >= lasting {
            return;
        }
    }
}

/// 开着文件夹时别的程序写了、改了、删了 `.hidden`：列表和文件夹树马上照它说的藏起来、露出来。
#[tokio::test]
async fn the_lists_follow_the_hidden_list_as_it_is_edited() {
    let home = tempfile::tempdir().unwrap();
    for folder in ["Music", "Public", "Public2"] {
        fs::create_dir(home.path().join(folder)).unwrap();
    }
    let list = home.path().join(".hidden");
    let mut shell = Shell::new(home.path());
    let opened = (shell.browser).navigate_to(home.path().into(), NavigationMode::RecordHistory);
    shell.run(opened);
    shell.settle().await;

    let edits: [(&dyn Fn(), &[&str]); 4] = [
        (&|| (), &["Music", "Public", "Public2"]),
        (
            &|| fs::write(&list, "Public").unwrap(),
            &["Music", "Public2"],
        ),
        (&|| fs::write(&list, "Music\nPublic2").unwrap(), &["Public"]),
        (
            &|| fs::remove_file(&list).unwrap(),
            &["Music", "Public", "Public2"],
        ),
    ];
    for (edit, shown) in edits {
        edit();
        shell.settle().await;
        let tab = shell.browser.tab();
        let listed: Vec<_> = tab.entries.iter().map(|entry| entry.name()).collect();
        assert_eq!(listed, shown);
        let tree = shell.browser.folder_tree.as_ref().unwrap().rows();
        let in_tree: Vec<_> = tree.iter().map(|row| row.name).collect();
        assert_eq!(in_tree, shown);
    }
}

/// 列表和监听一起开始，列完到听上之间的变化没人报：刚变过的、已经没了的，一听上就要求重读一遍。
#[tokio::test]
async fn a_folder_that_changed_just_before_it_was_watched_is_read_again() {
    let workspace = tempfile::tempdir().unwrap();
    let folder = |name: &str| workspace.path().join(name);
    fs::create_dir(folder("just_changed")).unwrap();
    fs::create_dir(folder("still")).unwrap();
    let long_ago = SystemTime::now() - Duration::from_secs(3600);
    let still = fs::File::open(folder("still")).unwrap();
    still.set_modified(long_ago).unwrap();

    for (name, read_again) in [("just_changed", true), ("gone", true), ("still", false)] {
        let watch = directory_watch_subscription(folder(name), true);
        let (_, start) = watch.into_streams().remove(0);
        let first = tokio::time::timeout(Duration::from_millis(300), start().next()).await;
        let asked = matches!(
            first,
            Ok(Some(Message::ObservedDirectoryChanges(changes)))
                if matches!(changes.changes[..], [ResolvedEntryChange::RescanRequired])
        );
        assert_eq!(asked, read_again, "{name}");
    }
}
