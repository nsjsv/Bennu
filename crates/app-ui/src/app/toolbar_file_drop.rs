//! 把文件拖到工具栏按钮上松手：当作选中了这些文件再按这个按钮。哪些按钮能接只在
//! [`DroppedFilesCommand::for_target`] 定义；执行都交给按钮平时用的那些入口，不另写一套。

use std::path::PathBuf;

use desktop_linux::{ApplicationLaunch, DefaultOpenings};
use crate::task::Task;

use super::actions::ActionSubject;
use super::global_error::GlobalErrorSource;
use super::toolbar::ToolbarMessage;
use super::FileBrowser;
use crate::actions::ActionId;
use crate::commands::{open_with_launch_command, plan_default_openings};
use crate::model::{
    DestructiveActionConfirmation, FileDropTarget, Message, NavigationMode, PendingOperation,
    TransferSources,
};
use crate::shortcuts::{ShortcutAction, ShortcutTarget};
use crate::toolbar::ToolbarItem;

/// 拖到「打开」上的文件一次最多静静开几个窗口，再多先问。
const QUIET_WINDOW_LIMIT: usize = 5;

/// 能接拖来的文件的按钮，各自对这些文件做什么。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DroppedFilesCommand {
    /// 自定义动作：按它自己的类型规则判断适不适用。
    Action(ActionId),
    Trash,
    /// 照常先确认。
    DeletePermanently,
    CopyToOtherPane,
    MoveToOtherPane,
    CopyPath,
    Properties,
    EditTags,
    /// 一个文件夹就进去；文件按默认程序分组交给它们。
    Open,
    /// 只收文件夹。
    AddToFavorites,
    /// 文件夹本身，文件用它所在的文件夹；拖了几个按第一个。
    OpenTerminal,
}

impl DroppedFilesCommand {
    /// 这个按钮接不接文件。其余按钮（切视图、开关面板、导航……）对「这些文件」没有意思。
    pub(crate) fn for_target(target: &ShortcutTarget) -> Option<Self> {
        use ShortcutAction as A;
        let action = match target {
            ShortcutTarget::Action(id) => return Some(Self::Action(id.clone())),
            ShortcutTarget::Builtin(action) => action,
        };
        Some(match action {
            A::Delete => Self::Trash,
            A::DeletePermanently => Self::DeletePermanently,
            A::CopyToOtherPane => Self::CopyToOtherPane,
            A::MoveToOtherPane => Self::MoveToOtherPane,
            A::CopyPath => Self::CopyPath,
            A::FileProperties => Self::Properties,
            A::EditTags => Self::EditTags,
            A::OpenSelected => Self::Open,
            A::AddToFavorites => Self::AddToFavorites,
            A::OpenExternalTerminal => Self::OpenTerminal,
            _ => return None,
        })
    }
}

impl FileBrowser {
    /// 栏里这一项接不接拖来的文件、接了算哪个落点：视图按它挂落点标记，按钮按它亮起。
    /// LocalSend 入口和收藏设备就是侧栏那两种落点，落地同一条路。
    pub(crate) fn toolbar_item_drop_target(&self, item: &ToolbarItem) -> Option<FileDropTarget> {
        match item {
            ToolbarItem::Button(target) => self
                .toolbar_button_takes_files(target)
                .then(|| FileDropTarget::ToolbarButton(target.clone())),
            ToolbarItem::LocalSend => Some(FileDropTarget::LocalSend),
            ToolbarItem::LocalSendDevice(fingerprint) => {
                Some(FileDropTarget::LocalSendDevice(fingerprint.clone()))
            }
            ToolbarItem::AddressBar
            | ToolbarItem::SearchBox
            | ToolbarItem::SelectionSummary
            | ToolbarItem::KeyboardStatus
            | ToolbarItem::TerminalDrawer
            | ToolbarItem::Separator
            | ToolbarItem::FlexibleSpace => None,
        }
    }

    /// 拖着文件正停在这一项上。平时（没在拖）直接返回，不为每一项算落点。
    pub(super) fn toolbar_item_is_drop_hovered(&self, item: &ToolbarItem) -> bool {
        let Some(hovered) = self
            .file_drop_session
            .as_ref()
            .and_then(|session| session.hovered_target.as_ref())
        else {
            return false;
        };
        self.toolbar_item_drop_target(item).as_ref() == Some(hovered)
    }

    /// 这个按钮此刻能不能接文件：复制 / 移动到另一侧要有能放进去的另一侧。
    fn toolbar_button_takes_files(&self, target: &ShortcutTarget) -> bool {
        match DroppedFilesCommand::for_target(target) {
            Some(DroppedFilesCommand::CopyToOtherPane | DroppedFilesCommand::MoveToOtherPane) => {
                self.other_pane_landing().is_some()
            }
            Some(_) => true,
            None => false,
        }
    }

    /// 松手：先在后台查一遍每个路径是不是文件夹（界面线程不碰磁盘），查不到的——压缩包里的
    /// 成员、已经不在的——丢掉，再执行。
    pub(in crate::app) fn drop_files_on_toolbar_button(
        &mut self,
        target: &ShortcutTarget,
        paths: Vec<PathBuf>,
    ) -> Task<Message> {
        let Some(command) = DroppedFilesCommand::for_target(target) else {
            return Task::none();
        };
        Task::perform(inspect_dropped_paths(paths), move |items| {
            Message::Toolbar(ToolbarMessage::DroppedFilesInspected {
                command: command.clone(),
                items,
            })
        })
    }

    /// `items` 是拖来的、查得到的路径和它是不是文件夹。
    pub(super) fn run_dropped_files_command(
        &mut self,
        command: DroppedFilesCommand,
        items: Vec<(PathBuf, bool)>,
    ) -> Task<Message> {
        if items.is_empty() {
            return Task::none();
        }
        let paths = || {
            items
                .iter()
                .map(|(path, _)| path.clone())
                .collect::<Vec<_>>()
        };
        match command {
            DroppedFilesCommand::Action(id) => {
                self.run_action_or_hint(&id, &ActionSubject::Items(items))
            }
            DroppedFilesCommand::Trash => self.trash_explicit_paths(paths()),
            DroppedFilesCommand::DeletePermanently => {
                self.request_destructive_action_confirmation(
                    DestructiveActionConfirmation::DeletePermanently { paths: paths() },
                );
                Task::none()
            }
            DroppedFilesCommand::CopyToOtherPane => {
                self.land_dropped_in_other_pane(PendingOperation::Copy, paths())
            }
            DroppedFilesCommand::MoveToOtherPane => {
                self.land_dropped_in_other_pane(PendingOperation::Move, paths())
            }
            DroppedFilesCommand::CopyPath => self.copy_paths_text(&paths()),
            DroppedFilesCommand::Properties => {
                match crate::model::FilePropertiesTargetSet::new(paths()) {
                    Ok(targets) => self.open_file_properties_targets(targets),
                    Err(_) => Task::none(),
                }
            }
            DroppedFilesCommand::EditTags => self.open_tag_editor(paths()),
            DroppedFilesCommand::Open => self.open_dropped_items(items),
            DroppedFilesCommand::AddToFavorites => Task::batch(
                items
                    .into_iter()
                    .filter(|(_, is_directory)| *is_directory)
                    .map(|(path, _)| self.add_sidebar_bookmark(path))
                    .collect::<Vec<_>>(),
            ),
            DroppedFilesCommand::OpenTerminal => {
                let (path, is_directory) = items.into_iter().next().expect("上面查过不为空");
                let directory = if is_directory {
                    Some(path)
                } else {
                    path.parent().map(PathBuf::from)
                };
                directory.map_or_else(Task::none, |directory| self.open_terminal_here(directory))
            }
        }
    }

    fn land_dropped_in_other_pane(
        &mut self,
        operation: fn(TransferSources) -> PendingOperation,
        paths: Vec<PathBuf>,
    ) -> Task<Message> {
        let Some(destination) = self.other_pane_landing() else {
            return Task::none();
        };
        let sources = TransferSources {
            paths,
            access: desktop_linux::FileAccess::Own,
        };
        self.land_operation_in(destination, operation(sources))
            .unwrap_or_else(Task::none)
    }

    /// 只拖了一个文件夹就进去；文件按默认程序分组，同一个程序的一次交给它（一堆图片进同一个
    /// 看图窗口）。夹在一堆文件里的文件夹不进：一次只能停在一个地方。
    fn open_dropped_items(&mut self, items: Vec<(PathBuf, bool)>) -> Task<Message> {
        if let [(directory, true)] = items.as_slice() {
            return self.navigate_to(directory.clone(), NavigationMode::RecordHistory);
        }
        let files = items
            .into_iter()
            .filter(|(_, is_directory)| !is_directory)
            .map(|(path, _)| path)
            .collect::<Vec<_>>();
        if files.is_empty() {
            return Task::none();
        }
        Task::perform(plan_default_openings(files), |planned| {
            Message::Toolbar(ToolbarMessage::DroppedFilesPlanned(planned))
        })
    }

    /// 窗口不多就开；会开出很多窗口时先问（拖错一堆文件不该一下铺满屏幕）。
    pub(super) fn accept_planned_openings(
        &mut self,
        planned: Result<DefaultOpenings, String>,
    ) -> Task<Message> {
        match planned {
            Ok(openings) if openings.windows() > QUIET_WINDOW_LIMIT => {
                self.many_openings = Some(openings);
                Task::none()
            }
            Ok(openings) => self.open_planned(openings),
            Err(error) => {
                self.show_global_error_from(GlobalErrorSource::Launch, error);
                Task::none()
            }
        }
    }

    pub(super) fn confirm_many_openings(&mut self) -> Task<Message> {
        self.many_openings
            .take()
            .map_or_else(Task::none, |openings| self.open_planned(openings))
    }

    /// 类型没有默认程序的文件一起进打开方式，和单个文件打开失败时一样让人挑程序。
    fn open_planned(&mut self, openings: DefaultOpenings) -> Task<Message> {
        let terminal = self.terminal_emulator.clone();
        let mut tasks = openings
            .by_application
            .into_iter()
            .map(|opening| {
                open_with_launch_command(
                    opening.paths,
                    ApplicationLaunch::Installed(opening.desktop_id),
                    None,
                    terminal.clone(),
                )
            })
            .collect::<Vec<_>>();
        if !openings.without_default.is_empty() {
            tasks.push(self.show_open_with(openings.without_default, None));
        }
        Task::batch(tasks)
    }
}

async fn inspect_dropped_paths(paths: Vec<PathBuf>) -> Vec<(PathBuf, bool)> {
    let mut items = Vec::with_capacity(paths.len());
    for path in paths {
        if let Ok(metadata) = tokio::fs::metadata(&path).await {
            items.push((path, metadata.is_dir()));
        }
    }
    items
}

#[cfg(test)]
#[path = "toolbar_file_drop_tests.rs"]
mod tests;
