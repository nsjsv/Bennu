//! 规则：写了 `[watch]` 的动作自己跑。监视它的文件夹（和打开文件夹时同一个监视器，不进子文件夹），
//! 新出现、改名过来、改过的文件等 `SETTLE` 不再变、也没有谁开着它在写（下载、复制、录屏写完了）再按
//! 查询比对，对得上就对它跑这个动作。比对在本地做，和搜索服务的后备遍历是同一套（名字、按名字猜的类型、大小、时间）：服务
//! 没有“索引变了”的推送。
//!
//! 开着几个窗口就是几个进程，规则只由其中一个跑（见 [`crate::sole_process`]），不然一个文件处理几遍，还会
//! 互相处理对方做出来的。
//!
//! 只管监视开始以后的变化。同一个文件一条规则只跑一次；动作做出来的文件也算处理过，不然“转成
//! webp”会把自己的输出再转一遍。一分钟里超过 `MOST_PER_MINUTE` 个就停下这条规则、通知一次，重启
//! 后恢复：一下子来这么多多半是解压、同步，不是要一个个处理的。

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use crate::sole_process::{sole_process_subscription, SoleProcessLock};
use crate::subscription::Subscription;
use crate::task::Task;
use file_core::watch::{watch_directory, DirectoryEntryChanges, ResolvedEntryChange};
use file_core::FileKind;
use file_search::filter_semantics::EntryFacts;
use file_search::text_matching::{normalize_search_text, SearchTerms};
use file_search::SearchFileKind;
use futures::SinkExt;

use super::run::{FinishedRun, RunPlan};
use super::ActionMessage;
use crate::actions::ActionId;
use crate::app::FileBrowser;
use crate::commands::publish_desktop_notification_command;
use crate::model::Message;

/// 文件这么久没再变才算写完。
const SETTLE: Duration = Duration::from_secs(2);
/// 一条规则一分钟里最多处理这么多个文件。
const MOST_PER_MINUTE: usize = 100;
const MINUTE: Duration = Duration::from_secs(60);
const WATCH_DEBOUNCE: Duration = Duration::from_millis(250);
const RULES_LOCK_FILE_NAME: &str = "action-rules.lock";

#[derive(Debug, Default)]
pub(crate) struct Rules {
    /// 规则归这个进程跑：拿着直到进程退出，关了窗口还在后台做完的那一份做出来的，接手的才不会当成新文件。
    turn: Option<Arc<SoleProcessLock>>,
    handled: HashMap<(ActionId, PathBuf), Handled>,
    /// 正等着写完的：一个文件只等一份。
    settling: HashSet<(ActionId, PathBuf)>,
    recent: HashMap<ActionId, VecDeque<Instant>>,
    /// 做完了、还没通知的：这条规则手上还有别的在做。
    unannounced: HashMap<ActionId, FinishedRun>,
    stopped: HashSet<ActionId>,
}

/// 这条路径上处理过的文件。还在那里时不管怎么改都是同一个；离开过以后，回来的还是那一份（撤销、改名）才算
/// 处理过，名字一样的另一份照跑。
#[derive(Debug, Clone, Default)]
struct Handled {
    /// 最后一次看到的大小和修改时间；动作刚做出来、还没看过的没有。
    seen: Option<FileStamp>,
    left: bool,
}

type FileStamp = (u64, Option<SystemTime>);

impl Rules {
    /// 规则跑出来的文件：它不再拿它们跑。
    pub(super) fn remember_results(&mut self, rule: &ActionId, results: &[PathBuf]) {
        self.handled.extend(
            results
                .iter()
                .map(|path| ((rule.clone(), path.clone()), Handled::default())),
        );
    }

    fn note_left(&mut self, rule: &ActionId, path: PathBuf) -> Option<Handled> {
        let handled = self.handled.get_mut(&(rule.clone(), path))?;
        handled.left = true;
        Some(handled.clone())
    }

    fn doubt_all(&mut self, rule: &ActionId) {
        for ((handled_by, _), handled) in &mut self.handled {
            if handled_by == rule {
                handled.left = true;
            }
        }
    }

    fn already_handled(&mut self, rule: &ActionId, path: &Path, file: &SettledFile) -> bool {
        let Some(handled) = self.handled.get_mut(&(rule.clone(), path.to_path_buf())) else {
            return false;
        };
        if handled.left && handled.seen != Some(file.stamp()) {
            return false;
        }
        *handled = Handled {
            seen: Some(file.stamp()),
            left: false,
        };
        true
    }

    /// 这一分钟里还能再处理一个：能就记下这一个。
    fn take_turn(&mut self, rule: &ActionId, now: Instant) -> bool {
        let recent = self.recent.entry(rule.clone()).or_default();
        while recent
            .front()
            .is_some_and(|at| now.duration_since(*at) >= MINUTE)
        {
            recent.pop_front();
        }
        if recent.len() >= MOST_PER_MINUTE {
            return false;
        }
        recent.push_back(now);
        true
    }
}

/// 写完了的文件这一刻的样子，比对查询用。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SettledFile {
    size: u64,
    modified: Option<SystemTime>,
    accessed: Option<SystemTime>,
    created: Option<SystemTime>,
    /// 查询里可能有 `标签:`；比对在界面线程上，不能那时再读盘。
    tags: Vec<file_core::Tag>,
}

impl SettledFile {
    /// 没有访问时间：谁读一下（画缩略图）它就变，文件并没有变。
    fn stamp(&self) -> FileStamp {
        (self.size, self.modified)
    }
}

impl FileBrowser {
    /// 每条规则监视它的文件夹；动作文件改了，订阅跟着换。别的进程在跑规则时只等着接手。
    pub(crate) fn rule_watch_subscriptions(&self) -> Vec<Subscription<Message>> {
        let watches: Vec<_> = self
            .action_library
            .definitions()
            .iter()
            .filter_map(|definition| {
                let watch = definition.watch.as_ref()?;
                Some((definition.id.clone(), watch.folder.clone()))
            })
            .collect();
        if watches.is_empty() {
            return Vec::new();
        }
        if self.rules.turn.is_none() {
            return vec![sole_process_subscription(RULES_LOCK_FILE_NAME, |lock| {
                Message::Action(ActionMessage::RulesTurnTaken(lock))
            })];
        }
        watches
            .into_iter()
            .map(|watch| Subscription::run_with(watch, rule_watch_stream))
            .collect()
    }

    pub(super) fn accept_rules_turn(
        &mut self,
        lock: Result<Arc<SoleProcessLock>, String>,
    ) -> Task<Message> {
        match lock {
            Ok(lock) => {
                self.rules.turn = Some(lock);
                Task::none()
            }
            Err(error) => {
                self.show_global_error(tr!("Rules are not running: %1", error));
                Task::none()
            }
        }
    }

    /// 文件夹里有变化：新出现、改名过来、改过的普通文件，等它写完。
    pub(super) fn accept_rule_folder_changes(
        &mut self,
        rule: ActionId,
        changes: DirectoryEntryChanges,
    ) -> Task<Message> {
        if self.rules.stopped.contains(&rule) {
            return Task::none();
        }
        let mut settling = Vec::new();
        for change in changes.changes {
            let entry = match change {
                ResolvedEntryChange::Added(entry) | ResolvedEntryChange::ContentChanged(entry) => {
                    entry
                }
                ResolvedEntryChange::Renamed { from, to } => {
                    if let Some(handled) = self.rules.note_left(&rule, from) {
                        let renamed = (rule.clone(), to.path().to_path_buf());
                        self.rules.handled.insert(renamed, handled);
                    }
                    to
                }
                ResolvedEntryChange::Removed { path } => {
                    self.rules.note_left(&rule, path);
                    continue;
                }
                // 漏了哪些变化不知道，处理过的可能已经换了一份。
                ResolvedEntryChange::RescanRequired => {
                    self.rules.doubt_all(&rule);
                    continue;
                }
            };
            let path = entry.path().to_path_buf();
            if entry.kind() == FileKind::File
                && self.rules.settling.insert((rule.clone(), path.clone()))
            {
                settling.push(settle(rule.clone(), path));
            }
        }
        Task::batch(settling)
    }

    /// 写完了：没处理过、对得上查询、这一分钟还没满就跑。等着的时候没了的（`None`）不跑。
    pub(super) fn accept_rule_file_settled(
        &mut self,
        rule: ActionId,
        path: PathBuf,
        file: Option<SettledFile>,
    ) -> Task<Message> {
        self.rules.settling.remove(&(rule.clone(), path.clone()));
        let Some(file) = file else {
            return Task::none();
        };
        if self.rules.stopped.contains(&rule) || self.rules.already_handled(&rule, &path, &file) {
            return Task::none();
        }
        let Some(definition) = self
            .action_library
            .definitions()
            .iter()
            .find(|definition| definition.id == rule)
            .cloned()
        else {
            return Task::none();
        };
        let Some(watch) = &definition.watch else {
            return Task::none();
        };
        if path.parent() != Some(watch.folder.as_path())
            || !matches_query(&watch.query, &path, &file)
        {
            return Task::none();
        }
        if !self.rules.take_turn(&rule, Instant::now()) {
            self.rules.stopped.insert(rule);
            return publish_desktop_notification_command(
                tr!("Rule “%1” stopped", definition.name),
                tr!(
                    "More than %1 files came in a minute; it runs again after Bennu restarts",
                    MOST_PER_MINUTE
                ),
            );
        }
        self.rules.handled.insert(
            (rule.clone(), path.clone()),
            Handled {
                seen: Some(file.stamp()),
                left: false,
            },
        );
        let plan = RunPlan {
            rule: Some(rule),
            ..RunPlan::from(&*definition)
        };
        self.start_action_run(plan, vec![path])
    }

    /// 规则跑完了一次。手上还有别的就先攒着，最后一个做完一起说：一下子来几十个文件，不弹几十条通知。
    pub(super) fn announce_rule_run(
        &mut self,
        rule: ActionId,
        finished: FinishedRun,
    ) -> Task<Message> {
        let told = match self.rules.unannounced.remove(&rule) {
            Some(earlier) => earlier.joined_by(finished),
            None => finished,
        };
        if self.action_runs.working_for(&rule) {
            self.rules.unannounced.insert(rule, told);
            return Task::none();
        }
        self.action_notification_command(&told)
    }
}

/// 隔 `SETTLE` 看一眼，直到和上一眼一样、也没有谁开着它在写。
fn settle(rule: ActionId, path: PathBuf) -> Task<Message> {
    let looked_at = path.clone();
    Task::perform(once_settled(looked_at), move |file| {
        Message::Action(ActionMessage::RuleFileSettled { rule, path, file })
    })
}

/// 等着的时候没了、换成了别的东西是 `None`。
async fn once_settled(path: PathBuf) -> Option<SettledFile> {
    let mut last_stamp = None;
    loop {
        let looked_at = path.clone();
        let (file, being_written) = tokio::task::spawn_blocking(move || look_at(&looked_at))
            .await
            .expect("看文件的线程不会崩")?;
        if last_stamp == Some(file.stamp()) && !being_written {
            return Some(file);
        }
        last_stamp = Some(file.stamp());
        tokio::time::sleep(SETTLE).await;
    }
}

fn look_at(path: &Path) -> Option<(SettledFile, bool)> {
    let metadata = std::fs::symlink_metadata(path).ok()?;
    let file = metadata.is_file().then(|| SettledFile {
        size: metadata.len(),
        modified: metadata.modified().ok(),
        accessed: metadata.accessed().ok(),
        created: metadata.created().ok(),
        tags: file_core::read_tags(path).unwrap_or_default(),
    })?;
    Some((file, file_core::writers::someone_is_writing(path)))
}

/// 和搜索服务的后备遍历同一套比对：词都在名字里，筛选（类型按名字猜）都满足。只有拼音不认：规则会动
/// 文件，写的字母就是字母。
fn matches_query(query: &str, path: &Path, file: &SettledFile) -> bool {
    let Ok(found) = crate::super_box::read_find_query(query) else {
        return false;
    };
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let search_name = normalize_search_text(&name);
    if !SearchTerms::parse(&found.terms).all_in_name(&search_name) {
        return false;
    }
    let types = file_core::mime::MimeDatabase::system();
    let mime_type = file_core::mime::type_for_name_only(&types, path);
    let milliseconds = |time: Option<SystemTime>| {
        time.and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
            .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
    };
    found.search_filters.resolve(&types).matches(&EntryFacts {
        search_name: &search_name,
        kind: SearchFileKind::File,
        mime_type: mime_type.as_deref(),
        size: file.size,
        modified_ms: milliseconds(file.modified),
        accessed_ms: milliseconds(file.accessed),
        created_ms: milliseconds(file.created),
        tags: &file.tags,
    })
}

fn rule_watch_stream(
    (rule, folder): &(ActionId, PathBuf),
) -> impl futures::Stream<Item = Message> + 'static {
    let (rule, folder) = (rule.clone(), folder.clone());
    bennu_ui_types::stream::channel(8, async move |mut output| {
        let mut watcher = watch_directory(&folder, WATCH_DEBOUNCE).await;
        while let Some(changes) = watcher.recv().await {
            let message = Message::Action(ActionMessage::RuleFolderChanged {
                rule: rule.clone(),
                changes,
            });
            if output.send(message).await.is_err() {
                break;
            }
        }
        futures::future::pending().await
    })
}

#[cfg(test)]
#[path = "rules_tests.rs"]
mod tests;
