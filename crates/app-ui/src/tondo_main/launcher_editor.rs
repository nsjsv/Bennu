//! 编辑启动器：上面是图标和名称，下面是说明、图标、命令、在哪个文件夹里跑；网址的只有网址。

use bennu_theme::icons::IconSymbol;
use desktop_linux::{LauncherKind, LauncherProblem};
use tondo_ui::{
    button, container, fill, icon, image, paragraph, row, swap, switch, text_input, Align, Element,
    TextSize, Tone,
};

use super::dialogs::{cancel, field, framed_scrolling};
use super::MainShell;
use crate::app::asks::path_name;
use crate::app::launcher_editing::{
    LauncherEdit, LauncherEditing, LauncherMessage, LauncherPick, LauncherSaving,
};
use crate::model::Message;
use crate::search_result_text::location_text;

pub(super) const WIDTH: f32 = 480.0;
/// 名称左边的图标多大；找不到图标时通用的那个也占这么大，换的时候旁边不动。
const LAUNCHER_ICON: f32 = 48.0;
const SYMBOL_ICON: f32 = 32.0;

pub(super) fn launcher_editor(shell: &MainShell, editing: &LauncherEditing) -> Element<MainShell> {
    let launcher = &editing.launcher;
    let name = line(&launcher.name, LauncherEdit::Name);
    let mut body = vec![
        row![
            picture(shell, editing),
            container(field(tr!("Name"), name)).width(fill()),
        ]
        .gap(14.0)
        .align(Align::End)
        .into(),
        field(
            tr!("Description"),
            line(&launcher.comment, LauncherEdit::Comment),
        ),
        field(
            tr!("Icon"),
            picked(line(&launcher.icon, LauncherEdit::Icon), LauncherPick::Icon),
        ),
    ];
    match launcher.kind {
        LauncherKind::Application => body.extend([
            field(
                tr!("Command"),
                picked(
                    line(&launcher.command, LauncherEdit::Command),
                    LauncherPick::Program,
                ),
            ),
            field(
                tr!("Working Folder"),
                picked(
                    line(&launcher.working_directory, LauncherEdit::WorkingDirectory),
                    LauncherPick::WorkingDirectory,
                ),
            ),
            switch(tr!("Run in a terminal"), launcher.in_terminal)
                .on_toggle(|shell: &mut MainShell, on| {
                    shell.dispatch(edited(LauncherEdit::InTerminal(on)));
                })
                .into(),
        ]),
        LauncherKind::Link => body.push(field(
            tr!("Web Address"),
            line(&launcher.address, LauncherEdit::Address),
        )),
    }
    if let Some(own_copy) = editing.own_copy() {
        let copied_to = location_text(own_copy, &shell.browser.home_dir);
        let words = tr!(
            "This launcher belongs to the system. Your changes are saved in a copy of your own in %1.",
            copied_to
        );
        body.push(note(words, Tone::Muted).key("自己的一份"));
    }
    body.extend(trouble(editing).map(|words| note(words, Tone::Danger).key("出错")));
    let mut save = button(match editing.progress {
        LauncherSaving::Saving => tr!("Saving…"),
        LauncherSaving::Editing | LauncherSaving::Failed(_) => tr!("Save"),
    })
    .primary();
    if editing.can_save() {
        save = save.on_press(submit);
    }
    framed_scrolling(
        tr!("Edit Launcher"),
        Some(path_name(&editing.path)),
        body,
        vec![cancel(), save.into()],
    )
}

fn submit(shell: &mut MainShell) {
    shell.dispatch(Message::Launcher(LauncherMessage::Submitted));
}

fn edited(edit: LauncherEdit) -> Message {
    Message::Launcher(LauncherMessage::Edited(edit))
}

fn line(value: &str, edit: fn(String) -> LauncherEdit) -> Element<MainShell> {
    text_input(value)
        .on_change(move |shell: &mut MainShell, value| shell.dispatch(edited(edit(value))))
        .on_submit(submit)
        .width(fill())
        .into()
}

/// 说明和出错的原因可能长，写不下就换行。
fn note(words: String, tone: Tone) -> Element<MainShell> {
    paragraph(words).size(TextSize::Caption).tone(tone).into()
}

/// 能打字，也能从文件选择窗口里挑。
fn picked(input: Element<MainShell>, pick: LauncherPick) -> Element<MainShell> {
    let choose = button(tr!("Choose...")).on_press(move |shell: &mut MainShell| {
        shell.dispatch(Message::Launcher(LauncherMessage::PickRequested(pick)));
    });
    row![input, choose].gap(6.0).align(Align::Center).into()
}

/// 改图标的名字时，找到了就淡过去，找不到是通用的那个。
fn picture(shell: &MainShell, editing: &LauncherEditing) -> Element<MainShell> {
    let shown: Element<MainShell> = match &editing.icon {
        Some(found) => image(found.clone())
            .width(LAUNCHER_ICON)
            .height(LAUNCHER_ICON)
            .into(),
        None => container(icon(shell.pictures.symbol(IconSymbol::Monitor)).size(SYMBOL_ICON))
            .center()
            .width(LAUNCHER_ICON)
            .height(LAUNCHER_ICON)
            .into(),
    };
    let shown = shown.key(editing.icon.as_ref().map(tondo::Image::identity));
    swap(shown).into()
}

fn trouble(editing: &LauncherEditing) -> Option<String> {
    if let Some(problem) = editing.problem() {
        return Some(match problem {
            LauncherProblem::NameMissing => tr!("Enter a name."),
            LauncherProblem::CommandMissing => tr!("Enter the command to run."),
            LauncherProblem::CommandUnreadable(reason) => {
                tr!("The command can't be run: %1", reason)
            }
            LauncherProblem::AddressInvalid => {
                tr!("Enter a full address, like https://example.com")
            }
        });
    }
    match &editing.progress {
        LauncherSaving::Failed(error) => Some(tr!("Could not save: %1", error)),
        LauncherSaving::Editing | LauncherSaving::Saving => None,
    }
}
