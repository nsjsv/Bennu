//! 盖在主窗口上的对话框：一次一个。
//! 对话框一直在描述里（关的时候要缩回去），没有要问的就是空的。

use bennu_preview::entry_icons::path_entry_icon;
use file_core::FileKind;
use tondo_ui::keyboard::Key;
use tondo_ui::{
    button, checkbox, column, container, dialog, fill, gathering, item, paragraph, pile, reveal,
    row, scroll, space, swap, text, Align, Corner, Edges, Element, Length, TextSize, Tone,
};

use super::file_cards::{self, Face};
use super::keys::key_pressed;
use super::{
    archive_creation, batch_rename, checksum, convert, launcher_editor, new_folders, open_with,
    secrets, shortcut_help, MainShell,
};
use crate::app::asks::{self, AnswerLook, Ask, AskBody, AskedFile, AskedFiles};
use crate::app::Modal;
pub(super) use crate::dialog_parts::{actions, hint};
use crate::incoming_question_view::{incoming_question, QUESTION_WIDTH};
use crate::model::{
    AdvancedNewFolderMessage, BatchRenameMessage, Message, TransferConflictChoice,
    TransferConflictMetadata, TransferConflictState,
};
use crate::network_connections::NetworkConnectionMessage;
use crate::view::{
    conflict_modified_label, conflict_section_title, conflict_size_label, conflict_title,
    ConflictFileSectionKind,
};

const WIDTH: f32 = 440.0;
const CONFLICT_WIDTH: f32 = 560.0;
const CONFLICT_ICON: f32 = 48.0;
/// 问到的文件画多大。
const ASKED_FACE: Face = Face {
    side: 48.0,
    icon: 48.0,
};

pub(super) fn dialogs(shell: &MainShell) -> Element<MainShell> {
    let browser = &shell.browser;
    let asking = match browser.modal() {
        Some(modal) => asking(shell, modal),
        // F1 一览盖在开着的框上面；关掉回到原来那个。
        None => match &browser.shortcut_help {
            Some(help) => Some((
                shortcut_help::shortcut_help(shell, help),
                shortcut_help::WIDTH,
                Message::DismissFloating,
            )),
            None => working(shell),
        },
    };
    let Some((content, width, dismiss)) = asking else {
        return dialog(None).into();
    };
    let naming_folders = matches!(browser.modal(), Some(Modal::AdvancedNewFolder(_)));
    let listing_shortcuts = browser.modal().is_none() && browser.shortcut_help.is_some();
    // Esc 是不做了。
    dialog(Some(content))
        .width(width)
        .on_key(move |input| {
            // 一览开着时再按一次它的键就关（哪个键由状态机认）；名单里回车是换行，建要按 Ctrl+回车。
            let asked = match input.key {
                // 翻页、到头是滚一览自己。
                Key::Escape | Key::Tab | Key::PageUp | Key::PageDown | Key::Home | Key::End => {
                    false
                }
                Key::Enter => naming_folders && input.modifiers.ctrl,
                _ => listing_shortcuts,
            };
            let pressed = asked.then(|| key_pressed(input)).flatten()?;
            Some(Box::new(move |shell: &mut MainShell| {
                shell.dispatch(pressed)
            }))
        })
        .on_dismiss(move |shell: &mut MainShell| shell.dispatch(dismiss.clone()))
        .into()
}

/// 框里是什么、多宽、Esc 发什么。冲突都答完了的那一下没有要问的，不是对话框的也没有。
fn asking<'a>(
    shell: &'a MainShell,
    modal: Modal<'a>,
) -> Option<(Element<MainShell>, f32, Message)> {
    Some(match modal {
        Modal::Destructive(confirmation) => ask(shell, asks::destructive(confirmation)),
        Modal::ManyOpenings(openings) => ask(shell, asks::many_openings(openings)),
        Modal::RunProgram(program) => ask(shell, asks::run_program(program)),
        Modal::AdminOpen(prompt) => ask(shell, asks::admin_open(prompt)),
        Modal::FileDrop(prompt) => ask(shell, asks::file_drop(prompt)),
        Modal::SpaceShortage(prompt) => ask(shell, asks::space_shortage(prompt)),
        Modal::TransferConflict(state) => (
            transfer_conflict(shell, state)?,
            CONFLICT_WIDTH,
            Message::TransferConflictCancelRequested,
        ),
        Modal::Incoming(question) => (
            incoming_question(shell, &question),
            QUESTION_WIDTH,
            Message::Transfer(question.dismissal()),
        ),
        Modal::ArchiveExtraction(state) => (
            secrets::archive_extraction(state),
            WIDTH,
            Message::DismissFloating,
        ),
        Modal::ArchiveMemberPassword(state) => (
            secrets::archive_member_password(state),
            WIDTH,
            Message::DismissFloating,
        ),
        Modal::EncryptedUnlock(unlock) => (
            secrets::encrypted_unlock(unlock),
            WIDTH,
            Message::DismissFloating,
        ),
        Modal::NetworkAddress(open) => (
            secrets::network_address(open),
            WIDTH,
            Message::DismissFloating,
        ),
        Modal::TagDeletion(deletion) => ask(shell, asks::tag_deletion(deletion)),
        // 从工具栏下面弹出来的（`tag_editor`）。
        Modal::TagEditor(_) => return None,
        Modal::BatchRename(state) => (
            batch_rename::batch_rename(shell, state),
            batch_rename::WIDTH,
            Message::BatchRename(BatchRenameMessage::Cancel),
        ),
        Modal::AdvancedNewFolder(state) => (
            new_folders::new_folders(shell, state),
            new_folders::WIDTH,
            Message::AdvancedNewFolder(AdvancedNewFolderMessage::Cancel),
        ),
        Modal::NetworkConnectionEditor(editor) => (
            secrets::network_connection_editor(editor),
            WIDTH,
            Message::NetworkConnection(NetworkConnectionMessage::EditorCanceled),
        ),
    })
}

/// 没有要先答的时，右键菜单、快捷键开的要填几项的框（打开方式）；Esc、点外面都是不做了。
fn working(shell: &MainShell) -> Option<(Element<MainShell>, f32, Message)> {
    let browser = &shell.browser;
    if let Some(state) = &browser.archive_creation {
        return Some((
            archive_creation::archive_creation(state),
            archive_creation::WIDTH,
            Message::DismissFloating,
        ));
    }
    if let Some(state) = &browser.convert {
        return Some((
            convert::convert(shell, state),
            convert::WIDTH,
            convert::dismissal(state),
        ));
    }
    if let Some(editing) = &browser.launcher_editing {
        return Some((
            launcher_editor::launcher_editor(shell, editing),
            launcher_editor::WIDTH,
            Message::DismissFloating,
        ));
    }
    if let Some(state) = &browser.checksum {
        return Some((
            checksum::checksum(shell, state),
            checksum::WIDTH,
            Message::DismissFloating,
        ));
    }
    if let Some(state) = &browser.open_with {
        return Some((
            open_with::open_with(shell, state),
            open_with::WIDTH,
            Message::DismissFloating,
        ));
    }
    // 设置里改了要重启才生效的（显卡、字体）：照对话框问。
    if browser.restart_notice_visible {
        return Some((restart_notice(), WIDTH, Message::RestartNoticeDismissed));
    }
    None
}

fn restart_notice() -> Element<MainShell> {
    let message = |message: Message| move |shell: &mut MainShell| shell.dispatch(message.clone());
    framed(
        tr!("Restart Required"),
        None,
        vec![paragraph(tr!("This change takes effect after restarting Bennu.")).into()],
        vec![
            button(tr!("OK"))
                .plain()
                .on_press(message(Message::RestartNoticeDismissed))
                .into(),
            button(tr!("Restart"))
                .primary()
                .on_press(message(Message::RestartRequested))
                .into(),
        ],
    )
}

/// 只问一句、几个按钮的框。删掉回不来的那种回车不按红按钮。
fn ask(shell: &MainShell, ask: Ask) -> (Element<MainShell>, f32, Message) {
    let title = paragraph(ask.title).size(TextSize::Title).selectable(false);
    let mut heading = vec![Element::from(title)];
    if let Some(subtitle) = ask.subtitle {
        heading.push(
            text(subtitle)
                .size(TextSize::Caption)
                .tone(Tone::Muted)
                .into(),
        );
    }
    let body: Element<MainShell> = match ask.body {
        AskBody::Text(body) => hint(body),
        AskBody::Files(files, note) => {
            let names = asked_names(&files);
            let words = heading.into_iter().chain(names).chain([hint(note)]);
            let words = tondo_ui::column(words.collect()).gap(8.0).width(fill());
            heading = Vec::new();
            let asked = asked_picture(shell, &files)
                .into_iter()
                .chain([words.into()]);
            row(asked.collect()).gap(16.0).into()
        }
        AskBody::Hints(lines) => tondo_ui::column(lines.into_iter().map(hint).collect())
            .gap(6.0)
            .into(),
        AskBody::Choices(choices) => tondo_ui::column(
            choices
                .into_iter()
                .map(|(label, description, message)| {
                    let choice = item(
                        column![
                            text(label),
                            paragraph(description)
                                .size(TextSize::Caption)
                                .tone(Tone::Muted)
                                .selectable(false),
                        ]
                        .gap(2.0)
                        .padding(Edges::symmetric(10.0, 14.0))
                        .width(fill()),
                    )
                    .on_press(move |shell: &mut MainShell| shell.dispatch(message.clone()));
                    // 平时就看得出是能点的一块，几块一样宽。
                    container(choice)
                        .background(Tone::High)
                        .corner(Corner::Row)
                        .width(fill())
                        .into()
                })
                .collect(),
        )
        .gap(8.0)
        .into(),
    };
    let buttons = ask
        .answers
        .into_iter()
        .map(|answer| {
            let pressed = button(answer.label);
            let pressed = match answer.look {
                AnswerLook::Plain => pressed.plain(),
                AnswerLook::Deliberate => pressed,
                AnswerLook::Suggested => pressed.primary(),
                AnswerLook::Destructive => pressed.danger(),
            };
            let message = answer.message;
            pressed
                .on_press(move |shell: &mut MainShell| shell.dispatch(message.clone()))
                .into()
        })
        .collect();
    let content = column![
        tondo_ui::column(heading).gap(4.0),
        body,
        space(0, 4),
        actions(buttons),
    ]
    .gap(10.0)
    .into();
    (content, WIDTH, ask.dismiss)
}

/// 问到的文件叠成一摞，第一个在最上面；已经不在列表里的不画。
fn asked_picture(shell: &MainShell, files: &AskedFiles) -> Option<Element<MainShell>> {
    let listed = files.first.iter().rev();
    let listed: Vec<_> = listed
        .filter_map(|file| shell.browser.entry_for_path(&file.path))
        .collect();
    match listed.as_slice() {
        [] => None,
        [only] => Some(file_cards::picture(shell, only, ASKED_FACE)),
        several => {
            let cards = several.iter();
            let cards = cards.map(|item| file_cards::card(shell, item, ASKED_FACE.side));
            Some(pile(cards.collect()).into())
        }
    }
}

/// 不止一个时一行写一个名字，没写出来的说还有几个。
fn asked_names(files: &AskedFiles) -> Option<Element<MainShell>> {
    if files.first.len() < 2 {
        return None;
    }
    let name = |file: &AskedFile| text(file.name.as_str()).elide_middle().width(fill()).into();
    let others = (files.others > 0).then(|| {
        let others = text(tr!("and %1 more", files.others));
        others.size(TextSize::Caption).tone(Tone::Muted).into()
    });
    let names = files.first.iter().map(name).chain(others);
    Some(column(names.collect()).gap(2.0).width(fill()).into())
}

/// 复制、移动时同名的：留哪个，还有几个，后面的照这样办不办。
fn transfer_conflict(
    shell: &MainShell,
    state: &TransferConflictState,
) -> Option<Element<MainShell>> {
    let conflict = state.current_conflict()?;
    let mut heading = vec![Element::from(
        text(conflict_title(conflict)).size(TextSize::Title),
    )];
    // 还有别的冲突时写「第几个 / 一共几个」。
    if state.conflicts.len() > 1 {
        heading.push(
            text(format!(
                "{} / {}",
                state.current_index + 1,
                state.conflicts.len()
            ))
            .size(TextSize::Caption)
            .tone(Tone::Muted)
            .into(),
        );
    }
    let choice = |label: String, choice: TransferConflictChoice| -> Element<MainShell> {
        button(label)
            .on_press(move |shell: &mut MainShell| {
                shell.dispatch(Message::TransferConflictChoiceSelected(choice));
            })
            .into()
    };
    let mut buttons = vec![
        button(tr!("Cancel"))
            .plain()
            .on_press(|shell: &mut MainShell| {
                shell.dispatch(Message::TransferConflictCancelRequested);
            })
            .into(),
        choice(tr!("Skip"), TransferConflictChoice::Skip),
        choice(tr!("Keep Both"), TransferConflictChoice::KeepBoth),
    ];
    // 「合并」只在两头都是文件夹时有。
    let merge = conflict.can_merge();
    let merge = merge.then(|| choice(tr!("Merge"), TransferConflictChoice::Merge));
    let replace = choice(tr!("Replace"), TransferConflictChoice::Replace);
    buttons.push(row![replace, reveal(merge).gap(8.0)].into());
    // 答完一个换下一个：两边原地淡过去，按钮不动，能接着点。
    let asked = Element::from(
        column![
            tondo_ui::column(heading).gap(4.0),
            side(
                shell,
                ConflictFileSectionKind::Existing,
                &conflict.target_metadata,
                &conflict.target,
            ),
            side(
                shell,
                ConflictFileSectionKind::Incoming,
                &conflict.source_metadata,
                &conflict.source,
            ),
        ]
        .gap(14.0)
        .width(fill()),
    );
    Some(
        column![
            swap(asked.key(state.current_index)),
            checkbox(
                tr!("Apply this action to all files and folders"),
                state.apply_to_all,
            )
            .on_toggle(|shell: &mut MainShell, _| {
                shell.dispatch(Message::TransferConflictApplyToAllToggled);
            }),
            space(0, 4),
            actions(buttons),
        ]
        .gap(14.0)
        .into(),
    )
}

/// 冲突的一边：在哪、多大、什么时候改的。
fn side(
    shell: &MainShell,
    kind: ConflictFileSectionKind,
    metadata: &TransferConflictMetadata,
    path: &std::path::Path,
) -> Element<MainShell> {
    let file_kind = match metadata.is_directory {
        true => FileKind::Directory,
        false => FileKind::File,
    };
    let browser = &shell.browser;
    let icon = path_entry_icon(browser.user_config().file_icon_style, file_kind, path);
    column![
        text(conflict_section_title(kind, metadata, path)).size(TextSize::Heading),
        row![
            shell
                .pictures
                .entry_icon(icon, browser.is_dark(), CONFLICT_ICON),
            column![
                text(conflict_size_label(metadata)).tone(Tone::Muted),
                text(conflict_modified_label(metadata.modified)).tone(Tone::Muted),
            ]
            .gap(3.0)
            .width(fill()),
        ]
        .gap(12.0)
        .align(Align::Center),
    ]
    .gap(8.0)
    .into()
}

/// 标题（和下面一行小字）、内容、靠右的一排按钮。
pub(super) fn framed(
    title: String,
    subtitle: Option<String>,
    body: Vec<Element<MainShell>>,
    buttons: Vec<Element<MainShell>>,
) -> Element<MainShell> {
    let body = gathering(body).gap(10.0).into();
    sheet(title, subtitle, body, buttons)
}

/// 和 [`framed`] 一样，内容长（几块卡片）的：窗口矮、放不下时中间滚，标题和按钮一直在框里。
pub(super) fn framed_scrolling(
    title: String,
    subtitle: Option<String>,
    body: Vec<Element<MainShell>>,
    buttons: Vec<Element<MainShell>>,
) -> Element<MainShell> {
    let body = scroll(gathering(body).gap(10.0))
        .height(Length::Shrink)
        .flush();
    sheet(title, subtitle, body, buttons)
}

/// 内容自己管哪里滚的（上面有一排分段，只滚下面那一页）：要让的那几层都得是 [`Length::Shrink`]。
pub(super) fn sheet(
    title: String,
    subtitle: Option<String>,
    body: Element<MainShell>,
    buttons: Vec<Element<MainShell>>,
) -> Element<MainShell> {
    let mut heading = vec![Element::from(text(title).size(TextSize::Title))];
    heading.extend(subtitle.map(|subtitle| {
        text(subtitle)
            .size(TextSize::Caption)
            .tone(Tone::Muted)
            .into()
    }));
    column![
        tondo_ui::column(heading).gap(4.0),
        body,
        space(0, 4),
        actions(buttons),
    ]
    .gap(12.0)
    .height(Length::Shrink)
    .into()
}

/// 上面一行小字标签，下面是输入框。
pub(super) fn field(label: String, input: Element<MainShell>) -> Element<MainShell> {
    let heading = text(label.as_str())
        .size(TextSize::Caption)
        .tone(Tone::Muted);
    column![heading, container(input).named(label)]
        .gap(6.0)
        .into()
}

/// 原因可能很长：折行，能选着复制。
pub(super) fn error(words: String) -> Element<MainShell> {
    let words = paragraph(words).size(TextSize::Caption).tone(Tone::Danger);
    Element::from(words).key("出错")
}

pub(super) fn cancel() -> Element<MainShell> {
    button(tr!("Cancel"))
        .plain()
        .on_press(|shell: &mut MainShell| shell.dispatch(Message::DismissFloating))
        .into()
}

#[cfg(test)]
mod tests {
    use tondo::{Application, Canvas, Damage, FrameContext, Size};
    use tondo_ui::{Button, Item, Runtime, MAIN_WINDOW};

    use super::*;
    use crate::model::FileDropPrompt;
    use crate::tondo_main::preview_window::tests::shell;

    fn painted(shell: MainShell) -> Runtime<MainShell> {
        let mut runtime = Runtime::new(shell);
        let size = Size {
            width: 900,
            height: 600,
        };
        runtime.configure(MAIN_WINDOW, size, 1.0);
        let frame = FrameContext {
            now: std::time::Instant::now(),
            previous_frame: std::time::Duration::ZERO,
        };
        let mut canvas = Canvas::new(size.width, size.height);
        runtime.paint(MAIN_WINDOW, frame, &mut canvas, &mut Damage::default());
        runtime
    }

    /// 问删不删在标题句尾，「找不回来」在说明句尾：一行放不下就折行，不省略。
    #[test]
    fn a_question_longer_than_the_dialog_wraps_to_its_end() {
        let mut shell = shell();
        shell.browser.destructive_action_confirmation = Some(
            crate::model::DestructiveActionConfirmation::DeleteAsAdministrator {
                paths: vec!["/etc/a-name-too-long-for-one-line-of-the-title.conf".into()],
            },
        );
        let words = painted(shell).bounds_of::<tondo_ui::TextBlock>(MAIN_WINDOW);
        assert_eq!(words.len(), 2);
        assert!(words.iter().all(|line| line.height > 30), "{words:?}");
    }

    /// 拖进来问移动还是复制：两个选项一样宽，铺满框，右边和取消按钮对齐。
    #[test]
    fn the_choices_of_a_drop_are_equally_wide_and_fill_the_dialog() {
        let mut shell = shell();
        shell.browser.file_drop_prompt = Some(FileDropPrompt {
            paste_directory: "/home/demo".into(),
            access: desktop_linux::FileAccess::Own,
            paths: vec!["/tmp/a.txt".into()],
        });
        let runtime = painted(shell);
        let items = runtime.bounds_of::<Item<MainShell>>(MAIN_WINDOW);
        let cancel = runtime.bounds_of::<Button<MainShell>>(MAIN_WINDOW)[0];
        let (moving, copying) = (items[0], items[1]);
        assert_eq!((moving.x, moving.width), (copying.x, copying.width));
        assert_eq!(moving.right(), cancel.right());
        assert!(moving.width > 350, "{moving:?}");
    }
}
