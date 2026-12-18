//! 自定义动作接到文件管理器上：读动作文件夹、从菜单和快捷键开始一次运行、一步一步跑、
//! 结束时通知。动作文件本身的模型在 `crate::actions`。

mod editor;
mod library_loading;
mod notify;
mod rules;
mod run;
mod service_menu_launch;
mod steps;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::task::Task;

pub(crate) use editor::EditorMessage;
pub(crate) use library_loading::action_library_subscription;
pub(crate) use rules::Rules;
pub(crate) use run::{ActionRuns, RunPlan};
pub(crate) use steps::PreparedStep;

use super::FileBrowser;
use crate::actions::{ActionId, ActionLibrary, ApplicableActions};
use crate::model::{BrowserLocation, Message};

/// 动作作用在什么上。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ActionSubject {
    /// 选中的项。
    Selection,
    /// 一个文件夹：在空白处右键时的当前文件夹。
    Folder(PathBuf),
    /// 拖到动作按钮上的文件：路径和它是不是文件夹（松手时已在后台查过，都是真文件）。
    Items(Vec<(PathBuf, bool)>),
}

#[derive(Debug, Clone)]
pub(crate) enum ActionMessage {
    LibraryLoaded(ActionLibrary),
    Invoked {
        action: ActionId,
        subject: ActionSubject,
    },
    StepPrepared {
        run: u64,
        prepared: PreparedStep,
    },
    HintExpired,
    /// 服务菜单的进程启动完了；失败时带着原因。
    ServiceMenuEnded {
        name: String,
        result: Result<(), String>,
    },
    /// 设置页的“打开动作文件夹”：不存在时先建好（只有自己能进），再在新标签页里打开。
    FolderOpenRequested,
    FolderReady(Result<PathBuf, String>),
    /// 用默认程序打开一个动作文件（编辑页、写错的文件）。
    FileOpenRequested(PathBuf),
    Editor(EditorMessage),
    /// 规则监视的文件夹里有变化。
    RuleFolderChanged {
        rule: ActionId,
        changes: file_core::watch::DirectoryEntryChanges,
    },
    /// 规则看到的一个文件写完了（等了一会儿没再变）。
    RuleFileSettled {
        rule: ActionId,
        path: PathBuf,
        file: rules::SettledFile,
    },
}

/// 按了动作的快捷键、它却不适用时，底栏显示一会儿的说明。不弹窗：不打断正在做的事。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ActionHint {
    pub(crate) text: String,
    until: Instant,
}

const HINT_DURATION: Duration = Duration::from_secs(3);

impl FileBrowser {
    pub(super) fn handle_action_message(&mut self, message: ActionMessage) -> Task<Message> {
        match message {
            ActionMessage::RuleFolderChanged { rule, changes } => {
                self.accept_rule_folder_changes(rule, changes)
            }
            ActionMessage::RuleFileSettled { rule, path, file } => {
                self.accept_rule_file_settled(rule, path, file)
            }
            ActionMessage::LibraryLoaded(library) => {
                self.action_library = library;
                Task::none()
            }
            ActionMessage::Invoked { action, subject } => self.invoke_action(&action, subject),
            ActionMessage::StepPrepared { run, prepared } => self.accept_action_step(run, prepared),
            ActionMessage::FolderOpenRequested => {
                let folder = self.action_library.folder().to_path_buf();
                Task::perform(
                    async move {
                        let created = folder.clone();
                        tokio::task::spawn_blocking(move || {
                            crate::actions::ensure_action_folder(&created)
                        })
                        .await
                        .map_err(|error| error.to_string())??;
                        Ok(folder)
                    },
                    |ready| Message::Action(ActionMessage::FolderReady(ready)),
                )
            }
            ActionMessage::FolderReady(Ok(folder)) => self.open_directory_in_new_tab(folder),
            ActionMessage::FileOpenRequested(file) => {
                crate::commands::open_file_command(file, self.terminal_emulator.clone())
            }
            ActionMessage::Editor(message) => self.handle_editor_message(message),
            ActionMessage::FolderReady(Err(error)) => {
                self.show_global_error(error);
                Task::none()
            }
            ActionMessage::ServiceMenuEnded { name, result } => {
                if let Err(reason) = result {
                    self.show_global_error(tr!("%1 failed: %2", name, reason));
                }
                Task::none()
            }
            ActionMessage::HintExpired => {
                if self
                    .action_hint
                    .as_ref()
                    .is_some_and(|hint| hint.until <= Instant::now())
                {
                    self.action_hint = None;
                }
                Task::none()
            }
        }
    }

    /// 设置页、提示里一个快捷键目标的名字。动作文件不在时用它的文件名。
    pub(crate) fn shortcut_target_label(
        &self,
        target: &crate::shortcuts::ShortcutTarget,
    ) -> String {
        match target {
            crate::shortcuts::ShortcutTarget::Builtin(action) => action.label(),
            crate::shortcuts::ShortcutTarget::Action(id) => self
                .action_library
                .name(id)
                .map(str::to_owned)
                .unwrap_or_else(|| id.fallback_label()),
        }
    }

    /// 用键盘（快捷键、超级输入框）执行动作时作用在什么上：有选中项时对选中项，没有时对当前文件夹。
    pub(super) fn keyboard_action_subject(&self) -> Option<ActionSubject> {
        if self.selected_paths_for_operation().is_empty() {
            self.tab()
                .current_directory()
                .map(|directory| ActionSubject::Folder(directory.to_path_buf()))
        } else {
            Some(ActionSubject::Selection)
        }
    }

    /// 动作的快捷键：有选中项时对选中项，没有时对当前文件夹。
    pub(super) fn invoke_action_from_keyboard(&mut self, action: &ActionId) -> Task<Message> {
        let Some(subject) = self.keyboard_action_subject() else {
            return Task::none();
        };
        self.run_action_or_hint(action, &subject)
    }

    /// 适用就开始运行；不适用在底栏说一声（快捷键、拖到动作按钮上都走这里）。
    pub(super) fn run_action_or_hint(
        &mut self,
        action: &ActionId,
        subject: &ActionSubject,
    ) -> Task<Message> {
        if let Some(task) = self.start_if_applicable(action, subject) {
            return task;
        }
        let Some(name) = self.action_library.name(action) else {
            return Task::none();
        };
        let text = tr!("“%1” does not apply to the selected items", name);
        self.show_hint(text)
    }

    /// 底栏显示一会儿说明，不弹窗：动作不适用、选中了几个重复的文件。
    pub(crate) fn show_hint(&mut self, text: String) -> Task<Message> {
        let until = Instant::now() + HINT_DURATION;
        self.action_hint = Some(ActionHint { text, until });
        // 计时器要在运行时里建，放进 async 块里，等任务真正开始跑时才建。
        Task::perform(async { tokio::time::sleep(HINT_DURATION).await }, |()| {
            Message::Action(ActionMessage::HintExpired)
        })
    }

    /// 适用于这一批的动作。回收站里、压缩包里面没有动作：那里的东西是只读的。
    pub(crate) fn applicable_actions(&self, subject: &ActionSubject) -> ApplicableActions {
        let Some(items) = self.action_items(subject) else {
            return ApplicableActions::default();
        };
        self.applicable_to(&items)
    }

    fn applicable_to(&self, items: &[(PathBuf, bool)]) -> ApplicableActions {
        let target = self.action_library.target(
            items
                .iter()
                .map(|(path, is_directory)| (path.as_path(), *is_directory)),
        );
        self.action_library.applicable(&target)
    }

    fn invoke_action(&mut self, action: &ActionId, subject: ActionSubject) -> Task<Message> {
        self.context_menu = None;
        self.start_if_applicable(action, &subject)
            .unwrap_or_else(Task::none)
    }

    /// 菜单和快捷键共用的入口：动作适用于这一批时开始运行；不适用（或者这里不能有动作）时
    /// None。按快捷键时每次都重新判断，同 KIO。
    fn start_if_applicable(
        &mut self,
        action: &ActionId,
        subject: &ActionSubject,
    ) -> Option<Task<Message>> {
        let items = self.action_items(subject)?;
        let applicable = self.applicable_to(&items);
        let paths = items.into_iter().map(|(path, _)| path).collect();
        match action {
            ActionId::File(_) => {
                let definition = applicable
                    .own
                    .into_iter()
                    .find(|definition| definition.id == *action)?;
                Some(self.start_action_run(RunPlan::from(&*definition), paths))
            }
            ActionId::ServiceMenu(key) => {
                let definition = applicable
                    .service_menus
                    .into_iter()
                    .find(|definition| definition.key == *key)?;
                Some(self.launch_service_menu(&definition, paths))
            }
        }
    }

    /// 这一批的路径和它是不是文件夹；这里不能有动作时为 None。是不是文件夹看已经列出来的
    /// 条目，不读盘。
    fn action_items(&self, subject: &ActionSubject) -> Option<Vec<(PathBuf, bool)>> {
        let items = match subject {
            // 拖来的文件和这个标签在看哪里无关：回收站、压缩包里的限制管的是这里列出来的东西。
            ActionSubject::Items(items) => items.clone(),
            ActionSubject::Folder(folder) => {
                self.listing_can_have_actions().then_some(())?;
                vec![(folder.clone(), true)]
            }
            ActionSubject::Selection => {
                self.listing_can_have_actions().then_some(())?;
                self.selected_paths_for_operation()
                    .into_iter()
                    .map(|path| {
                        let is_directory = self.entry_for_path(&path).is_some_and(|entry| {
                            entry.followed_kind() == file_core::FileKind::Directory
                        });
                        (path, is_directory)
                    })
                    .collect()
            }
        };
        (!items.is_empty()).then_some(items)
    }

    /// 这个标签列出来的东西能不能有动作：回收站里、压缩包里面没有（那里的东西是只读的）。
    fn listing_can_have_actions(&self) -> bool {
        let tab = self.tab();
        tab.location != BrowserLocation::Trash
            && tab.current_directory().is_none_or(|directory| {
                file_core::archive_path_identity(directory)
                    == file_core::ArchivePathIdentity::RealFile
            })
    }
}

#[cfg(test)]
#[path = "menu_tests.rs"]
mod menu_tests;
