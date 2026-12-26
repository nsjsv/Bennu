//! 编辑启动器（`.desktop`）：右键一个启动器打开框，改名称、图标、命令这些，存回文件。

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use desktop_linux::{Launcher, LauncherList, LauncherProblem, LauncherSwitch, LauncherText};
use file_core::{mime::MimeDatabase, FileKind};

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
    PageChosen(LauncherPage),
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
    Written(LauncherField, String),
    Switched(LauncherSwitch, bool),
    /// 「加一个」的框里打的字：打了逗号、分号，前面的就成一块。
    Typed(LauncherList, String),
    /// 在那个框里按了回车。
    TypingFinished(LauncherList),
    Added(LauncherList, String),
    Removed(LauncherList, String),
    ShortcutAdded,
    ShortcutRemoved(String),
}

/// 能打字的框。快捷操作按它的标识认，别的键按键名认。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LauncherField {
    Text(LauncherText),
    ShortcutName(String),
    ShortcutIcon(String),
    ShortcutCommand(String),
    Other(String),
}

/// 不用打字、从文件选择窗口里挑的。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LauncherPick {
    Icon,
    Program,
    WorkingDirectory,
    RequiredProgram,
    ShortcutIcon(String),
    ShortcutProgram(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LauncherPage {
    Common,
    Advanced,
}

#[derive(Debug, Clone)]
pub(crate) struct LauncherEditing {
    pub(crate) path: PathBuf,
    saves_to: PathBuf,
    /// 打开时读到的：只写和它不一样的。
    before: Launcher,
    pub(crate) launcher: Launcher,
    pub(crate) page: LauncherPage,
    /// 各个「加一个」的框里还没成一块的字。
    typed: [String; LauncherList::ALL.len()],
    /// 打在文件类型的框里、认不出是什么类型的。
    pub(crate) unknown_type: Option<String>,
    pub(crate) icon: Option<tondo::Image>,
    pub(crate) progress: LauncherSaving,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LauncherSaving {
    Editing,
    Saving,
    Failed(String),
}

/// 中文输入法开着时打出来的也算。
const SEPARATORS: [char; 4] = [',', '，', ';', '；'];

impl LauncherEditing {
    pub(crate) fn new(path: PathBuf, saves_to: PathBuf, launcher: Launcher) -> Self {
        Self {
            path,
            saves_to,
            before: launcher.clone(),
            launcher,
            page: LauncherPage::Common,
            typed: Default::default(),
            unknown_type: None,
            icon: None,
            progress: LauncherSaving::Editing,
        }
    }

    /// 系统的启动器：改的存成自己的一份，存在哪里。
    pub(crate) fn own_copy(&self) -> Option<&Path> {
        (self.saves_to != self.path).then_some(self.saves_to.as_path())
    }

    pub(crate) fn typed(&self, list: LauncherList) -> &str {
        &self.typed[list as usize]
    }

    pub(crate) fn problem(&self) -> Option<LauncherProblem> {
        self.launcher.problem_after(&self.before)
    }

    pub(crate) fn can_save(&self) -> bool {
        self.progress != LauncherSaving::Saving
            && self.unknown_type.is_none()
            && self.problem().is_none()
    }

    fn apply(&mut self, edit: LauncherEdit) {
        let launcher = &mut self.launcher;
        match edit {
            LauncherEdit::Written(field, value) => {
                if let Some(text) = written(launcher, &field) {
                    *text = value;
                }
            }
            LauncherEdit::Switched(switch, on) => launcher[switch] = on,
            LauncherEdit::Typed(list, typed) => self.type_entries(list, &typed),
            LauncherEdit::TypingFinished(list) => self.finish_typing(list),
            LauncherEdit::Added(list, entry) => launcher[list].push(entry),
            LauncherEdit::Removed(list, entry) => launcher[list].retain(|kept| *kept != entry),
            LauncherEdit::ShortcutAdded => launcher.add_shortcut(),
            LauncherEdit::ShortcutRemoved(id) => {
                launcher.shortcuts.retain(|shortcut| shortcut.id() != id);
            }
        }
    }

    /// 有一段不行就停在那里，框里留着从这段起的原文。
    fn type_entries(&mut self, list: LauncherList, typed: &str) {
        if list == LauncherList::FileTypes {
            self.unknown_type = None;
        }
        let mut left = typed;
        while let Some((entry, after)) = left.split_once(SEPARATORS) {
            if !self.add_typed(list, entry) {
                break;
            }
            left = after;
        }
        self.typed[list as usize] = left.to_owned();
    }

    /// 框里剩下的也成一块。
    fn finish_typing(&mut self, list: LauncherList) {
        let typed = std::mem::take(&mut self.typed[list as usize]);
        self.type_entries(list, &typed);
        if self.unknown_type.is_none() {
            let left = std::mem::take(&mut self.typed[list as usize]);
            if !self.add_typed(list, &left) {
                self.typed[list as usize] = left;
            }
        }
    }

    fn add_typed(&mut self, list: LauncherList, entry: &str) -> bool {
        let entry = entry.trim();
        let entry = match list {
            LauncherList::FileTypes if !entry.is_empty() => match typed_file_type(entry) {
                Some(file_type) => file_type,
                None => {
                    self.unknown_type = Some(entry.to_owned());
                    return false;
                }
            },
            _ => entry.to_owned(),
        };
        let entries = &mut self.launcher[list];
        if !entry.is_empty() && !entries.contains(&entry) {
            entries.push(entry);
        }
        true
    }
}

/// 框里的字写在哪。从文件选择窗口里挑的回来得晚，那一项快捷操作可能已经删了。
fn written<'a>(launcher: &'a mut Launcher, field: &LauncherField) -> Option<&'a mut String> {
    match field {
        LauncherField::Text(text) => Some(&mut launcher[*text]),
        LauncherField::ShortcutName(id) => Some(&mut launcher.shortcut_mut(id)?.name),
        LauncherField::ShortcutIcon(id) => Some(&mut launcher.shortcut_mut(id)?.icon),
        LauncherField::ShortcutCommand(id) => Some(&mut launcher.shortcut_mut(id)?.command),
        LauncherField::Other(key) => {
            let mut others = launcher.others.iter_mut();
            Some(&mut others.find(|other| other.key == *key)?.value)
        }
    }
}

/// 打的是类型名（`image/png`）就用它，是后缀（`png`、`.png`）就查是什么类型。
fn typed_file_type(typed: &str) -> Option<String> {
    if typed.contains('/') {
        return Some(typed.to_owned());
    }
    let name = format!("x.{}", typed.trim_start_matches('.'));
    let types = MimeDatabase::system();
    types.type_from_name(OsStr::new(&name)).without_content()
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
            LauncherMessage::PageChosen(page) => {
                if let Some(editing) = &mut self.launcher_editing {
                    editing.page = page;
                }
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
                    if editing.launcher[LauncherText::Icon] == icon {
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

        let icon = launcher_icon_command(editing.launcher[LauncherText::Icon].clone());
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
        let shown_icon = editing.launcher[LauncherText::Icon].clone();
        editing.apply(edit);
        let icon = &editing.launcher[LauncherText::Icon];
        if *icon == shown_icon {
            return Task::none();
        }
        launcher_icon_command(icon.clone())
    }

    /// 在输入框里按回车也走这里：填的有问题、正在存时不存。
    fn save_edited_launcher(&mut self) -> Task<Message> {
        let Some(editing) = &mut self.launcher_editing else {
            return Task::none();
        };
        if editing.progress == LauncherSaving::Saving {
            return Task::none();
        }
        for list in LauncherList::ALL {
            editing.finish_typing(list);
        }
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
    let wanted = pick.clone();
    let chosen = move |chosen| Message::Launcher(LauncherMessage::Picked(pick.clone(), chosen));
    match wanted {
        LauncherPick::Icon | LauncherPick::ShortcutIcon(_) => {
            Task::perform(choose_picture(tr!("Choose an Icon")), chosen)
        }
        LauncherPick::Program
        | LauncherPick::RequiredProgram
        | LauncherPick::ShortcutProgram(_) => {
            Task::perform(choose_file(tr!("Choose a Program")), chosen)
        }
        LauncherPick::WorkingDirectory => {
            Task::perform(choose_directory(tr!("Choose a Folder")), chosen)
        }
    }
}

/// 启动器是文本文件，名字不是 UTF-8 的写不进去。
fn picked_edit(pick: LauncherPick, path: &Path) -> Option<LauncherEdit> {
    let path = path.to_str()?;
    let plain = || path.to_owned();
    let command = || desktop_linux::command_argument(path);
    let (field, value) = match pick {
        LauncherPick::Icon => (LauncherField::Text(LauncherText::Icon), plain()),
        LauncherPick::Program => (LauncherField::Text(LauncherText::Command), command()),
        LauncherPick::WorkingDirectory => {
            let folder = LauncherField::Text(LauncherText::WorkingDirectory);
            (folder, plain())
        }
        LauncherPick::RequiredProgram => {
            let program = LauncherField::Text(LauncherText::RequiredProgram);
            (program, plain())
        }
        LauncherPick::ShortcutIcon(id) => (LauncherField::ShortcutIcon(id), plain()),
        LauncherPick::ShortcutProgram(id) => (LauncherField::ShortcutCommand(id), command()),
    };
    Some(LauncherEdit::Written(field, value))
}

#[cfg(test)]
mod tests {
    use super::super::task_driving_tests::drive;
    use super::*;

    const PROGRAM: &str = "[Desktop Entry]\nType=Application\nName=Editor\nExec=editor\n";

    fn edit(edit: LauncherEdit) -> Message {
        Message::Launcher(LauncherMessage::Edited(edit))
    }

    fn write(text: LauncherText, value: &str) -> Message {
        edit(LauncherEdit::Written(
            LauncherField::Text(text),
            value.to_owned(),
        ))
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

        send(&mut browser, write(LauncherText::Name, "Pad")).await;
        send(
            &mut browser,
            edit(LauncherEdit::Switched(LauncherSwitch::InTerminal, true)),
        )
        .await;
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

        send(&mut browser, write(LauncherText::Command, "")).await;
        send(&mut browser, Message::Launcher(LauncherMessage::Submitted)).await;
        let editing = browser.launcher_editing.as_ref().unwrap();
        assert_eq!(editing.problem(), Some(LauncherProblem::CommandMissing));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), PROGRAM);

        std::fs::remove_file(&path).unwrap();
        send(&mut browser, write(LauncherText::Command, "pad")).await;
        send(&mut browser, Message::Launcher(LauncherMessage::Submitted)).await;
        let editing = browser.launcher_editing.as_ref().unwrap();
        assert!(matches!(editing.progress, LauncherSaving::Failed(_)));
        assert_eq!(editing.launcher[LauncherText::Command], "pad");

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
        let Some(LauncherEdit::Written(_, command)) = picked_edit(LauncherPick::Program, path)
        else {
            panic!("a program fills in the command");
        };
        assert_eq!(command, "'/opt/my tools/100%%.AppImage'");
    }

    /// 打逗号、分号前面的就成一块；存的时候框里剩下的也算。文件类型打后缀也行，认不出的留在框里、不让存。
    #[tokio::test]
    async fn typed_entries_become_pieces_and_nothing_typed_is_lost() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("editor.desktop");
        std::fs::write(&path, PROGRAM).unwrap();
        let mut browser = opened(&path).await;
        let typed = |list, typed: &str| edit(LauncherEdit::Typed(list, typed.to_owned()));

        send(
            &mut browser,
            typed(LauncherList::Keywords, "写字，note; 笔记"),
        )
        .await;
        send(
            &mut browser,
            typed(LauncherList::FileTypes, "png,nonsense-ending,"),
        )
        .await;
        send(&mut browser, Message::Launcher(LauncherMessage::Submitted)).await;
        let editing = browser.launcher_editing.as_ref().unwrap();
        assert_eq!(editing.unknown_type.as_deref(), Some("nonsense-ending"));
        assert_eq!(editing.typed(LauncherList::FileTypes), "nonsense-ending,");

        send(&mut browser, typed(LauncherList::FileTypes, "text/x-note")).await;
        send(&mut browser, Message::Launcher(LauncherMessage::Submitted)).await;
        assert!(browser.launcher_editing.is_none());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            PROGRAM.to_owned() + "Keywords=写字;note;笔记;\nMimeType=image/png;text/x-note;\n"
        );
    }

    /// 选文件的窗口开着时那一项快捷操作删掉了：挑回来的不要。
    #[tokio::test]
    async fn a_program_picked_for_a_shortcut_that_is_gone_is_dropped() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("editor.desktop");
        std::fs::write(&path, PROGRAM).unwrap();
        let mut browser = opened(&path).await;
        send(&mut browser, edit(LauncherEdit::ShortcutAdded)).await;
        let editing = browser.launcher_editing.as_ref().unwrap();
        let id = editing.launcher.shortcuts[0].id().to_owned();
        send(
            &mut browser,
            edit(LauncherEdit::ShortcutRemoved(id.clone())),
        )
        .await;

        let pick = LauncherPick::ShortcutProgram(id);
        let picked = LauncherMessage::Picked(pick, Ok(Some("/usr/bin/true".into())));
        send(&mut browser, Message::Launcher(picked)).await;
        let editing = browser.launcher_editing.as_ref().unwrap();
        assert_eq!(editing.launcher, editing.before);
    }
}
