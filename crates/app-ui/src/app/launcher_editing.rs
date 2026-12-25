//! 编辑启动器（`.desktop`）：右键一个启动器打开框，改名称、图标、命令这些，存回文件。

use std::path::{Path, PathBuf};

use desktop_linux::{Launcher, LauncherProblem};
use file_core::FileKind;

use super::FileBrowser;
use crate::commands::{
    choose_directory, choose_file, choose_picture, launcher_icon_command, read_launcher,
    save_launcher,
};
use crate::model::{BrowserLocation, Message};
use crate::task::Task;

#[derive(Debug, Clone)]
pub(crate) enum LauncherMessage {
    EditRequested(PathBuf),
    Read(Result<Box<LauncherEditing>, String>),
    Edited(LauncherEdit),
    PickRequested(LauncherPick),
    Picked(LauncherPick, Result<Option<PathBuf>, String>),
    /// `icon` 是照哪个名字找的：找的时候又改了名字的不要。
    IconLoaded {
        icon: String,
        image: Option<tondo::Image>,
    },
    Submitted,
    /// 存的是哪一个。
    Saved(PathBuf, Result<(), String>),
}

#[derive(Debug, Clone)]
pub(crate) enum LauncherEdit {
    Name(String),
    Comment(String),
    Icon(String),
    Command(String),
    WorkingDirectory(String),
    InTerminal(bool),
    Address(String),
}

/// 不用打字、从文件选择窗口里挑的。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LauncherPick {
    Icon,
    Program,
    WorkingDirectory,
}

#[derive(Debug, Clone)]
pub(crate) struct LauncherEditing {
    pub(crate) path: PathBuf,
    saves_to: PathBuf,
    /// 打开时读到的：只写和它不一样的。
    before: Launcher,
    pub(crate) launcher: Launcher,
    pub(crate) icon: Option<tondo::Image>,
    pub(crate) progress: LauncherSaving,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LauncherSaving {
    Editing,
    Saving,
    Failed(String),
}

impl LauncherEditing {
    pub(crate) fn new(path: PathBuf, saves_to: PathBuf, launcher: Launcher) -> Self {
        Self {
            path,
            saves_to,
            before: launcher.clone(),
            launcher,
            icon: None,
            progress: LauncherSaving::Editing,
        }
    }

    /// 系统的启动器：改的存成自己的一份，存在哪里。
    pub(crate) fn own_copy(&self) -> Option<&Path> {
        (self.saves_to != self.path).then_some(self.saves_to.as_path())
    }

    pub(crate) fn problem(&self) -> Option<LauncherProblem> {
        self.launcher.problem_after(&self.before)
    }

    pub(crate) fn can_save(&self) -> bool {
        self.progress != LauncherSaving::Saving && self.problem().is_none()
    }

    fn apply(&mut self, edit: LauncherEdit) {
        let launcher = &mut self.launcher;
        match edit {
            LauncherEdit::Name(name) => launcher.name = name,
            LauncherEdit::Comment(comment) => launcher.comment = comment,
            LauncherEdit::Icon(icon) => launcher.icon = icon,
            LauncherEdit::Command(command) => launcher.command = command,
            LauncherEdit::WorkingDirectory(directory) => launcher.working_directory = directory,
            LauncherEdit::InTerminal(in_terminal) => launcher.in_terminal = in_terminal,
            LauncherEdit::Address(address) => launcher.address = address,
        }
    }
}

impl FileBrowser {
    /// 菜单「编辑启动器」的出现条件：只选了这一个，是自己能读的 `.desktop` 文件。
    pub(in crate::app) fn is_editable_launcher(&self, path: &Path) -> bool {
        path.extension()
            .is_some_and(|extension| extension == "desktop")
            && self.tab().selected_paths.len() == 1
            && self.followed_entry_kind(path) == Some(FileKind::File)
            && !self.current_directory_is_inside_archive()
            && match self.tab().location {
                BrowserLocation::Directory(_) | BrowserLocation::Search(_) => true,
                BrowserLocation::Trash
                | BrowserLocation::Network(_)
                | BrowserLocation::Administrator(_) => false,
            }
    }

    pub(super) fn handle_launcher_message(&mut self, message: LauncherMessage) -> Task<Message> {
        match message {
            LauncherMessage::EditRequested(path) => Task::perform(read_launcher(path), |read| {
                Message::Launcher(LauncherMessage::Read(read.map(Box::new)))
            }),
            LauncherMessage::Read(Ok(editing)) => self.show_launcher(*editing),
            LauncherMessage::Read(Err(error)) => {
                self.show_global_error(error);
                Task::none()
            }
            LauncherMessage::Edited(edit) => self.edit_launcher(edit),
            LauncherMessage::PickRequested(pick) => pick_command(pick),
            LauncherMessage::Picked(pick, Ok(Some(path))) => match picked_edit(pick, &path) {
                Some(edit) => self.edit_launcher(edit),
                None => {
                    self.show_global_error(tr!(
                        "“%1” has a name that can't be written in a launcher",
                        path.display()
                    ));
                    Task::none()
                }
            },
            LauncherMessage::Picked(_, Ok(None)) => Task::none(),
            LauncherMessage::Picked(_, Err(error)) => {
                self.show_global_error(error);
                Task::none()
            }
            LauncherMessage::IconLoaded { icon, image } => {
                // 找图标、存文件都是异步回来的，框可能已经关了、换了一个。
                if let Some(editing) = &mut self.launcher_editing {
                    if editing.launcher.icon == icon {
                        editing.icon = image;
                    }
                }
                Task::none()
            }
            LauncherMessage::Submitted => self.save_edited_launcher(),
            LauncherMessage::Saved(path, saved) => {
                self.finish_saving_launcher(&path, saved);
                Task::none()
            }
        }
    }

    fn show_launcher(&mut self, editing: LauncherEditing) -> Task<Message> {
        self.open_with = None;
        self.archive_creation = None;
        self.archive_extraction = None;
        self.convert = None;
        self.shortcut_capture = None;
        self.operation_queue.close_panel();
        self.cancel_address_editing();

        let icon = launcher_icon_command(editing.launcher.icon.clone());
        self.launcher_editing = Some(editing);
        icon
    }

    fn edit_launcher(&mut self, edit: LauncherEdit) -> Task<Message> {
        let Some(editing) = &mut self.launcher_editing else {
            return Task::none();
        };
        // 正在存的就是现在填的这份，存完框就关了。
        if editing.progress == LauncherSaving::Saving {
            return Task::none();
        }
        editing.progress = LauncherSaving::Editing;
        let shown_icon = editing.launcher.icon.clone();
        editing.apply(edit);
        if editing.launcher.icon == shown_icon {
            return Task::none();
        }
        launcher_icon_command(editing.launcher.icon.clone())
    }

    /// 在输入框里按回车也走这里：填的有问题、正在存时不存。
    fn save_edited_launcher(&mut self) -> Task<Message> {
        let Some(editing) = &mut self.launcher_editing else {
            return Task::none();
        };
        if !editing.can_save() {
            return Task::none();
        }
        if editing.launcher == editing.before {
            self.launcher_editing = None;
            return Task::none();
        }
        editing.progress = LauncherSaving::Saving;
        let path = editing.path.clone();
        Task::perform(
            save_launcher(
                editing.path.clone(),
                editing.saves_to.clone(),
                editing.before.clone(),
                editing.launcher.clone(),
            ),
            move |saved| Message::Launcher(LauncherMessage::Saved(path.clone(), saved)),
        )
    }

    fn finish_saving_launcher(&mut self, path: &Path, saved: Result<(), String>) {
        let editing = self
            .launcher_editing
            .as_mut()
            .filter(|editing| editing.path == path && editing.progress == LauncherSaving::Saving);
        match (editing, saved) {
            (Some(_), Ok(())) => self.launcher_editing = None,
            (Some(editing), Err(error)) => editing.progress = LauncherSaving::Failed(error),
            (None, Ok(())) => {}
            (None, Err(error)) => self.show_global_error(error),
        }
    }
}

fn pick_command(pick: LauncherPick) -> Task<Message> {
    let chosen = move |chosen| Message::Launcher(LauncherMessage::Picked(pick, chosen));
    match pick {
        LauncherPick::Icon => Task::perform(choose_picture(tr!("Choose an Icon")), chosen),
        LauncherPick::Program => Task::perform(choose_file(tr!("Choose a Program")), chosen),
        LauncherPick::WorkingDirectory => {
            Task::perform(choose_directory(tr!("Choose a Folder")), chosen)
        }
    }
}

/// 启动器是文本文件，名字不是 UTF-8 的写不进去。
fn picked_edit(pick: LauncherPick, path: &Path) -> Option<LauncherEdit> {
    let path = path.to_str()?;
    Some(match pick {
        LauncherPick::Icon => LauncherEdit::Icon(path.to_owned()),
        LauncherPick::Program => LauncherEdit::Command(desktop_linux::command_argument(path)),
        LauncherPick::WorkingDirectory => LauncherEdit::WorkingDirectory(path.to_owned()),
    })
}

#[cfg(test)]
mod tests {
    use super::super::task_driving_tests::drive;
    use super::*;

    const PROGRAM: &str = "[Desktop Entry]\nType=Application\nName=Editor\nExec=editor\n";

    fn edit(edit: LauncherEdit) -> Message {
        Message::Launcher(LauncherMessage::Edited(edit))
    }

    async fn send(browser: &mut FileBrowser, message: Message) {
        let task = browser.update(message);
        drive(browser, task).await;
    }

    async fn opened(path: &Path) -> FileBrowser {
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        let request = LauncherMessage::EditRequested(path.to_path_buf());
        send(&mut browser, Message::Launcher(request)).await;
        browser
    }

    #[tokio::test]
    async fn saving_writes_the_file_and_closes_the_dialog() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("editor.desktop");
        std::fs::write(&path, PROGRAM).unwrap();
        let mut browser = opened(&path).await;

        send(&mut browser, edit(LauncherEdit::Name("Pad".to_owned()))).await;
        send(&mut browser, edit(LauncherEdit::InTerminal(true))).await;
        send(&mut browser, Message::Launcher(LauncherMessage::Submitted)).await;

        assert!(browser.launcher_editing.is_none());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            PROGRAM.replace("Editor", "Pad") + "Terminal=true\n"
        );
    }

    /// 填得不对就存不下去；存不了的时候填的都还在，写着原因，改好了能再存。
    #[tokio::test]
    async fn what_was_typed_stays_until_it_is_saved() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("editor.desktop");
        std::fs::write(&path, PROGRAM).unwrap();
        let mut browser = opened(&path).await;

        send(&mut browser, edit(LauncherEdit::Command(String::new()))).await;
        send(&mut browser, Message::Launcher(LauncherMessage::Submitted)).await;
        let editing = browser.launcher_editing.as_ref().unwrap();
        assert_eq!(editing.problem(), Some(LauncherProblem::CommandMissing));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), PROGRAM);

        std::fs::remove_file(&path).unwrap();
        send(&mut browser, edit(LauncherEdit::Command("pad".to_owned()))).await;
        send(&mut browser, Message::Launcher(LauncherMessage::Submitted)).await;
        let editing = browser.launcher_editing.as_ref().unwrap();
        assert!(matches!(editing.progress, LauncherSaving::Failed(_)));
        assert_eq!(editing.launcher.command, "pad");

        std::fs::write(&path, PROGRAM).unwrap();
        send(&mut browser, Message::Launcher(LauncherMessage::Submitted)).await;
        assert!(browser.launcher_editing.is_none());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            PROGRAM.replace("Exec=editor", "Exec=pad")
        );
    }

    #[tokio::test]
    async fn a_file_that_is_no_launcher_says_why_instead_of_opening() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("notes.desktop");
        std::fs::write(&path, "just text").unwrap();
        let browser = opened(&path).await;
        assert!(browser.launcher_editing.is_none());
        assert!(browser.global_error_notification.is_some());
    }

    /// 路径里有空格、`%` 的程序挑进来，命令照样只有它一个词。
    #[test]
    fn a_picked_program_is_quoted_for_the_command_line() {
        let path = Path::new("/opt/my tools/100%.AppImage");
        let Some(LauncherEdit::Command(command)) = picked_edit(LauncherPick::Program, path) else {
            panic!("a program fills in the command");
        };
        assert_eq!(command, "'/opt/my tools/100%%.AppImage'");
    }
}
