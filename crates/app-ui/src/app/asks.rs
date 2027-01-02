//! 只问一句、几个按钮的框写什么、按了发什么（删掉回不来的确认、一次开很多个、以管理员身份打开、
//! 放不下、拖进来是移动还是复制）：界面照它画。

use std::path::{Path, PathBuf};

use crate::formatting::format_middle_ellipsized_text;
use desktop_linux::FileClipboardOperation;

use super::admin_folders::{AdminFolderMessage, AdminOpenPrompt};
use super::programs::ProgramMessage;
use super::space_shortage::{SpaceShortageAnswer, SpaceShortagePrompt};
use super::tags::{TagDeletion, TagMessage};
use super::toolbar::ToolbarMessage;
use crate::commands::OfferedProgram;
use crate::formatting::item_count_label;
use crate::model::{DestructiveActionConfirmation, FileDropPrompt, Message, ReadFailureReason};
use file_core::TrashRestoreEntry;

/// 副标题里的名字最多这么多字。
const SUBTITLE_NAME_MAX_CHARS: usize = 32;
/// 标题里的，标题折得开。
const TITLE_NAME_MAX_CHARS: usize = 40;
/// 问到好多个文件时写出几个的名字。
const NAMED_FILES: usize = 3;

pub(crate) struct Ask {
    pub(crate) title: String,
    pub(crate) subtitle: Option<String>,
    pub(crate) body: AskBody,
    /// 从左往右；最后一个是默认的（回车按它），删掉回不来的除外。
    pub(crate) answers: Vec<Answer>,
    /// Esc、点了取消。
    pub(crate) dismiss: Message,
}

pub(crate) enum AskBody {
    /// 一句正文。
    Text(String),
    /// 问的是哪几个文件，再一句说明。
    Files(AskedFiles, String),
    /// 几行小字说明。
    Hints(Vec<String>),
    /// 几个选项，各带一行说明（拖进来是移动还是复制）。
    Choices(Vec<(String, String, Message)>),
}

/// 问到的文件：画出来、写名字的那几个，和没写出来的还有几个。
pub(crate) struct AskedFiles {
    pub(crate) first: Vec<AskedFile>,
    pub(crate) others: usize,
}

pub(crate) struct AskedFile {
    pub(crate) path: PathBuf,
    pub(crate) name: String,
}

impl AskedFiles {
    fn of<T>(asked: &[T], file: impl Fn(&T) -> AskedFile) -> Self {
        let first: Vec<_> = asked.iter().take(NAMED_FILES).map(file).collect();
        let others = asked.len() - first.len();
        Self { first, others }
    }

    fn at(paths: &[PathBuf]) -> Self {
        Self::of(paths, |path| AskedFile {
            path: path.clone(),
            name: path_name(path),
        })
    }
}

pub(crate) struct Answer {
    pub(crate) label: String,
    pub(crate) look: AnswerLook,
    pub(crate) message: Message,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum AnswerLook {
    Plain,
    Suggested,
    /// 要想一下再点的：不红，回车也不按它。
    Deliberate,
    /// 删了回不来：红色，回车不按它。
    Destructive,
}

fn answer(label: String, look: AnswerLook, message: Message) -> Answer {
    Answer {
        label,
        look,
        message,
    }
}

fn cancel(message: Message) -> Answer {
    answer(tr!("Cancel"), AnswerLook::Plain, message)
}

pub(crate) fn destructive(confirmation: &DestructiveActionConfirmation) -> Ask {
    use DestructiveActionConfirmation as Asked;
    let gone = || tr!("This cannot be undone.");
    let (title, body, confirm) = match confirmation {
        Asked::DeleteTrashEntries { entries } => {
            let file = |entry: &TrashRestoreEntry| AskedFile {
                path: entry.trash_path.clone(),
                name: path_name(&entry.original_path),
            };
            deletion(AskedFiles::of(entries, file), gone())
        }
        Asked::DeletePermanently { paths } => deletion(AskedFiles::at(paths), gone()),
        Asked::DeleteAsAdministrator { paths } => deletion(
            AskedFiles::at(paths),
            tr!(
                "It is deleted as administrator. There is no Trash here, so this cannot be undone."
            ),
        ),
        Asked::DeleteUntrashable { paths } => deletion(
            AskedFiles::at(paths),
            tr!("There is no Trash here, so this cannot be undone."),
        ),
        Asked::EmptyTrash => (
            tr!("Empty Trash?"),
            AskBody::Text(tr!(
                "Everything in the Trash is deleted. This cannot be undone."
            )),
            tr!("Empty Trash"),
        ),
    };
    Ask {
        title,
        subtitle: None,
        body,
        answers: vec![
            cancel(Message::DestructiveActionCanceled),
            answer(
                confirm,
                AnswerLook::Destructive,
                Message::DestructiveActionConfirmed,
            ),
        ],
        dismiss: Message::DestructiveActionCanceled,
    }
}

/// 删 `files` 时的标题、正文、按钮：一个的名字写在标题里。
fn deletion(files: AskedFiles, note: String) -> (String, AskBody, String) {
    let title = match (files.first.as_slice(), files.others) {
        ([only], 0) => tr!(
            "Delete “%1” permanently?",
            format_middle_ellipsized_text(&only.name, TITLE_NAME_MAX_CHARS)
        ),
        (first, others) => tr!(
            "Delete %1 permanently?",
            item_count_label(first.len() + others)
        ),
    };
    let body = AskBody::Files(files, note);
    (title, body, tr!("Delete Permanently"))
}

/// 删标签前问的：几个文件带着它、下级一起删，文件不动。撤销得回来，回车就是删。
pub(crate) fn tag_deletion(deletion: &TagDeletion) -> Ask {
    let canceled = Message::Tags(TagMessage::DeletionCanceled);
    Ask {
        title: tr!("Delete the tag “%1”?", deletion.branch.name.as_str()),
        subtitle: None,
        body: AskBody::Hints(tag_deletion_notes(deletion)),
        answers: vec![
            cancel(canceled.clone()),
            answer(
                tr!("Delete"),
                AnswerLook::Suggested,
                Message::Tags(TagMessage::DeletionConfirmed),
            ),
        ],
        dismiss: canceled,
    }
}

/// 删掉会怎么样，一句一行。
pub(crate) fn tag_deletion_notes(deletion: &TagDeletion) -> Vec<String> {
    let mut notes = Vec::new();
    if deletion.has_tags_below {
        notes.push(tr!("Tags below it are deleted too."));
    }
    match deletion.files {
        0 => notes.push(tr!("No item has it. It is only removed from the list.")),
        files => {
            notes.push(tr!(
                "It is on %1 items. The tag is taken off; the files stay as they are.",
                files
            ));
            notes.push(tr!(
                "Files in locations that aren't indexed, or on drives that aren't connected, keep the tag."
            ));
        }
    }
    notes
}

pub(crate) fn many_openings(openings: &desktop_linux::DefaultOpenings) -> Ask {
    let canceled = Message::Toolbar(ToolbarMessage::ManyOpeningsCanceled);
    Ask {
        title: tr!("Open All Files?"),
        subtitle: None,
        body: AskBody::Text(tr!(
            "This will open %1 separate windows.",
            openings.windows()
        )),
        answers: vec![
            cancel(canceled.clone()),
            answer(
                tr!("Open All"),
                AnswerLook::Suggested,
                Message::Toolbar(ToolbarMessage::ManyOpeningsConfirmed),
            ),
        ],
        dismiss: canceled,
    }
}

/// 双击的程序要不要运行。连按两次回车不能就把它跑起来，所以「运行」要自己点。
pub(crate) fn run_program(program: &OfferedProgram) -> Ask {
    let declined = Message::Program(ProgramMessage::OfferDeclined);
    let mut lines = vec![tr!(
        "Programs can change or delete your files. Run it only if you trust where it came from."
    )];
    let run = if program.needs_permission {
        lines.push(tr!(
            "It is not allowed to run yet; that will be changed first."
        ));
        tr!("Allow and Run")
    } else {
        tr!("Run")
    };
    Ask {
        title: tr!("Run This Program?"),
        subtitle: Some(format_middle_ellipsized_text(
            &path_name(&program.path),
            SUBTITLE_NAME_MAX_CHARS,
        )),
        body: AskBody::Hints(lines),
        answers: vec![
            cancel(declined.clone()),
            answer(
                run,
                AnswerLook::Deliberate,
                Message::Program(ProgramMessage::OfferAccepted),
            ),
        ],
        dismiss: declined,
    }
}

/// 进不去：为什么，要不要以管理员身份打开（授权没给、打不开时是「重试」）。
pub(crate) fn admin_open(prompt: &AdminOpenPrompt) -> Ask {
    let mut lines = read_failure_lines(&prompt.reason);
    if prompt.reason == ReadFailureReason::PermissionDenied {
        lines.push(tr!(
            "Opening it as administrator asks for your password. Changes there affect the system."
        ));
    }
    let dismissed = Message::AdminFolder(AdminFolderMessage::PromptDismissed);
    Ask {
        title: tr!("Open as Administrator"),
        subtitle: Some(path_name(&prompt.directory)),
        body: AskBody::Hints(lines),
        answers: vec![
            cancel(dismissed.clone()),
            answer(
                enter_again_label(&prompt.reason),
                AnswerLook::Suggested,
                Message::AdminFolder(AdminFolderMessage::Opened(prompt.directory.clone())),
            ),
        ],
        dismiss: dismissed,
    }
}

/// 进不去时那个按钮写什么。
pub(crate) fn enter_again_label(reason: &ReadFailureReason) -> String {
    match reason {
        ReadFailureReason::PermissionDenied => tr!("Open as Administrator"),
        ReadFailureReason::NotAuthorized
        | ReadFailureReason::AdministratorFailed(_)
        | ReadFailureReason::Unreadable(_) => tr!("Retry"),
    }
}

/// 文件夹进不去时说的话：文件区里、问要不要以管理员身份打开的框里都是它。
pub(crate) fn read_failure_lines(reason: &ReadFailureReason) -> Vec<String> {
    match reason {
        ReadFailureReason::PermissionDenied => vec![tr!("No permission to view this folder")],
        ReadFailureReason::NotAuthorized => vec![
            tr!("Administrator access was not granted."),
            tr!("The password prompt comes from your desktop's polkit agent."),
        ],
        ReadFailureReason::AdministratorFailed(reason) => {
            vec![tr!("Could not open as administrator: %1", reason)]
        }
        ReadFailureReason::Unreadable(reason) => vec![reason.clone()],
    }
}

/// 目标盘放不下：往哪儿写、要多少、剩多少；还一个字节都没写。
pub(crate) fn space_shortage(prompt: &SpaceShortagePrompt) -> Ask {
    let canceled = Message::SpaceShortageAnswered(SpaceShortageAnswer::Cancel);
    Ask {
        title: tr!("Not Enough Space"),
        subtitle: None,
        body: AskBody::Hints(vec![
            file_operations::space_shortage_reason(&prompt.shortage),
            tr!("Nothing has been written yet. Make some room, then press Retry."),
        ]),
        answers: vec![
            cancel(canceled.clone()),
            answer(
                tr!("Retry"),
                AnswerLook::Suggested,
                Message::SpaceShortageAnswered(SpaceShortageAnswer::Retry),
            ),
        ],
        dismiss: canceled,
    }
}

/// 拖进来的文件：移动还是复制。
pub(crate) fn file_drop(prompt: &FileDropPrompt) -> Ask {
    Ask {
        title: tr!("Drop Files"),
        subtitle: Some(into_subtitle(
            &item_count_label(prompt.paths.len()),
            &prompt.paste_directory,
        )),
        body: AskBody::Choices(vec![
            (
                tr!("Move"),
                tr!("Move files into the current folder."),
                Message::FileDropOperationSelected(FileClipboardOperation::Move),
            ),
            (
                tr!("Copy"),
                tr!("Copy files into the current folder."),
                Message::FileDropOperationSelected(FileClipboardOperation::Copy),
            ),
        ]),
        answers: vec![cancel(Message::FileDropCancelled)],
        dismiss: Message::FileDropCancelled,
    }
}

/// 标题下面那行「X，放到 Y」：完整路径太长，名字就够认出来。
pub(crate) fn into_subtitle(subject: &str, directory: &Path) -> String {
    tr!(
        "%1, into %2",
        format_middle_ellipsized_text(subject, SUBTITLE_NAME_MAX_CHARS),
        format_middle_ellipsized_text(&path_name(directory), SUBTITLE_NAME_MAX_CHARS)
    )
}

/// 框里说的是哪几个：一个就写名字，多了写几个。
pub(crate) fn sources_subject(sources: &[impl AsRef<Path>]) -> String {
    match sources {
        [source] => {
            format_middle_ellipsized_text(&path_name(source.as_ref()), SUBTITLE_NAME_MAX_CHARS)
        }
        sources => tr!("%1 items", sources.len()),
    }
}

/// 路径最后一段；根目录这类没有名字的用整个路径。
pub(crate) fn path_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(names: &[&str]) -> Ask {
        let paths = names.iter().map(|name| Path::new("/w").join(name));
        let paths = paths.collect();
        destructive(&DestructiveActionConfirmation::DeletePermanently { paths })
    }

    /// 删一个，标题里就是它的名字；删一堆，写几个的名字和一共几个，再多也只写这几个。
    #[test]
    fn a_deletion_says_which_files_go() {
        assert!(asked(&["a.txt"]).title.contains("a.txt"));

        let many = asked(&["a", "b", "c", "d", "e"]);
        assert!(many.title.contains('5'));
        let AskBody::Files(files, _) = many.body else {
            panic!("说的是哪几个文件");
        };
        let named: Vec<_> = files.first.iter().map(|file| file.name.as_str()).collect();
        assert_eq!((named, files.others), (vec!["a", "b", "c"], 2));
    }
}
