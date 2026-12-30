//! 编辑启动器：普通页是图标、名称、命令和别处怎么找到它，高级页一块块列出规范里剩下的；快捷操作、别的键在
//! `launcher_lists.rs`。网址的没有命令那些。

use bennu_theme::icons::IconSymbol;
use desktop_linux::{LauncherKind, LauncherList, LauncherProblem, LauncherSwitch, LauncherText};
use tondo_ui::{
    button, column, container, fill, icon, pages, paragraph, row, scroll, segmented, swap, switch,
    text, text_input, unfold, Align, Edges, Element, Length, TextSize, Tone,
};

use super::convert::{card, control_row, Row};
use super::dialogs::{cancel, field, sheet};
use super::launcher_lists::{categories, entries, other_keys, shortcuts};
use super::MainShell;
use crate::app::asks::path_name;
use crate::app::icon_picker::IconUse;
use crate::app::launcher_editing::{
    written_icon, LauncherEdit, LauncherEditing, LauncherField, LauncherMessage, LauncherPage,
    LauncherPick, LauncherSaving,
};
use crate::model::Message;
use crate::search_result_text::location_text;

pub(super) const WIDTH: f32 = 520.0;
/// 名称左边的图标多大；找不到图标时通用的那个也占这么大，换的时候旁边不动。
const LAUNCHER_ICON: f32 = 48.0;
const SYMBOL_ICON: f32 = 32.0;
const FIELD_GAP: f32 = 12.0;

pub(super) fn launcher_editor(shell: &MainShell, editing: &LauncherEditing) -> Element<MainShell> {
    let (depth, page) = match editing.page {
        LauncherPage::Common => (0, common(shell, editing)),
        LauncherPage::Advanced => (1, advanced(shell, editing)),
    };
    let tabs = segmented([tr!("Common"), tr!("Advanced")], depth)
        .on_select(|shell: &mut MainShell, chosen| {
            let page = match chosen {
                0 => LauncherPage::Common,
                _ => LauncherPage::Advanced,
            };
            shell.dispatch(Message::Launcher(LauncherMessage::PageChosen(page)));
        })
        .width(fill());
    let page = scroll(column(page).gap(FIELD_GAP))
        .height(Length::Shrink)
        .flush();
    let own_copy = editing.own_copy().map(|own_copy| {
        let copied_to = location_text(own_copy, &shell.browser.home_dir);
        note(
            tr!(
                "This launcher belongs to the system. Your changes are saved in a copy of your own in %1.",
                copied_to
            ),
            Tone::Muted,
        )
    });
    let trouble = trouble(editing).map(|words| note(words, Tone::Danger));
    let mut save = button(match editing.progress {
        LauncherSaving::Saving => tr!("Saving…"),
        LauncherSaving::Editing | LauncherSaving::Failed(_) => tr!("Save"),
    })
    .primary();
    if editing.can_save() {
        save = save.on_press(submit);
    }
    let body = column![
        tabs,
        column![
            pages(depth, page.key(depth)),
            unfold(own_copy).gap(FIELD_GAP),
            unfold(trouble).gap(FIELD_GAP),
        ]
        .height(Length::Shrink),
    ]
    .gap(FIELD_GAP)
    .height(Length::Shrink);
    sheet(
        tr!("Edit Launcher"),
        Some(path_name(&editing.path)),
        body.into(),
        vec![cancel(), save.into()],
    )
}

fn common(shell: &MainShell, editing: &LauncherEditing) -> Vec<Element<MainShell>> {
    let launcher = &editing.launcher;
    let mut page = vec![
        row![
            picture(shell, editing),
            container(field(tr!("Name"), text_line(editing, LauncherText::Name))).width(fill()),
        ]
        .gap(14.0)
        .align(Align::End)
        .into(),
        field(
            tr!("Kind of Program"),
            text_line(editing, LauncherText::GenericName),
        ),
        field(
            tr!("Description"),
            text_line(editing, LauncherText::Comment),
        ),
        field(
            tr!("Icon"),
            picked(
                text_line(editing, LauncherText::Icon),
                Message::IconPickerRequested(IconUse::Launcher),
            ),
        ),
    ];
    match launcher.kind {
        LauncherKind::Application => page.extend([
            field(
                tr!("Command"),
                picked(
                    text_line(editing, LauncherText::Command),
                    pick(LauncherPick::Program),
                ),
            ),
            field(
                tr!("Working Folder"),
                picked(
                    text_line(editing, LauncherText::WorkingDirectory),
                    pick(LauncherPick::WorkingDirectory),
                ),
            ),
            field(tr!("Category"), categories(editing)),
            field(
                tr!("Search Words"),
                entries(editing, LauncherList::Keywords, tr!("Add a word")),
            ),
            field(
                tr!("Opens These Files"),
                entries(
                    editing,
                    LauncherList::FileTypes,
                    tr!("An ending like .png, or a type like image/png"),
                ),
            ),
            toggle(
                editing,
                tr!("Run in a terminal"),
                LauncherSwitch::InTerminal,
            ),
        ]),
        LauncherKind::Link => page.push(field(
            tr!("Web Address"),
            text_line(editing, LauncherText::Address),
        )),
    }
    page.push(toggle(
        editing,
        tr!("Leave out of the application list"),
        LauncherSwitch::Unlisted,
    ));
    page
}

fn advanced(shell: &MainShell, editing: &LauncherEditing) -> Vec<Element<MainShell>> {
    let desktops = |list| {
        // 打什么名字不好猜：现在这个桌面叫什么就提示什么。
        let current = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        entries(editing, list, current)
    };
    let mut showing = vec![
        stacked_row(
            tr!("Only on these desktops"),
            None,
            desktops(LauncherList::OnlyOnDesktops),
        ),
        stacked_row(
            tr!("Not on these desktops"),
            None,
            desktops(LauncherList::NotOnDesktops),
        ),
    ];
    let mut page = Vec::new();
    if editing.launcher.kind == LauncherKind::Application {
        page.extend([
            card(
                tr!("Starting"),
                vec![
                    stacked_row(
                        tr!("Environment Variables"),
                        Some(tr!("NAME=value, separated by spaces")),
                        text_line(editing, LauncherText::Environment),
                    ),
                    switch_row(
                        editing,
                        tr!("Use the dedicated graphics card"),
                        Some(tr!("On computers with two of them")),
                        LauncherSwitch::DedicatedGraphics,
                    ),
                    switch_row(
                        editing,
                        tr!("Show that it is starting"),
                        Some(tr!("Until its window appears")),
                        LauncherSwitch::StartupNotify,
                    ),
                    switch_row(
                        editing,
                        tr!("Start through D-Bus"),
                        Some(tr!("Only for programs made for it")),
                        LauncherSwitch::ThroughBus,
                    ),
                    stacked_row(
                        tr!("Interfaces It Offers"),
                        None,
                        entries(
                            editing,
                            LauncherList::Interfaces,
                            "org.example.Name".to_owned(),
                        ),
                    ),
                ],
            ),
            card(
                tr!("Window"),
                vec![
                    stacked_row(
                        tr!("Window Class"),
                        Some(tr!("Lets the taskbar tell which windows belong to it")),
                        text_line(editing, LauncherText::WindowClass),
                    ),
                    switch_row(
                        editing,
                        tr!("Has a single window"),
                        Some(tr!("Can't open another one while it is running")),
                        LauncherSwitch::SingleWindow,
                    ),
                ],
            ),
            shortcuts(shell, editing),
        ]);
        showing.push(stacked_row(
            tr!("Only when this program exists"),
            None,
            picked(
                text_line(editing, LauncherText::RequiredProgram),
                pick(LauncherPick::RequiredProgram),
            ),
        ));
    }
    showing.push(switch_row(
        editing,
        tr!("Treat as not installed"),
        Some(tr!("Gone from every list, and opens no files")),
        LauncherSwitch::Disabled,
    ));
    page.push(card(tr!("Where It Appears"), showing));
    page.extend(other_keys(editing));
    page
}

/// 控件比右边那一栏宽的一行：名字在上，控件在下面占满。
pub(super) fn stacked_row(
    label: String,
    caption: Option<String>,
    control: Element<MainShell>,
) -> Row {
    let mut words = vec![Element::from(text(label.as_str()))];
    words.extend(caption.map(|caption| {
        let caption = paragraph(caption).size(TextSize::Caption);
        caption.tone(Tone::Muted).into()
    }));
    let control = container(control).named(label.clone());
    let lines = column![column(words).gap(2.0), control]
        .gap(8.0)
        .padding(Edges::symmetric(8.0, 0.0))
        .width(fill());
    (label, lines.into())
}

fn switch_row(
    editing: &LauncherEditing,
    label: String,
    caption: Option<String>,
    which: LauncherSwitch,
) -> Row {
    control_row(label, caption, toggle(editing, String::new(), which))
}

fn toggle(editing: &LauncherEditing, label: String, which: LauncherSwitch) -> Element<MainShell> {
    switch(label, editing.launcher[which])
        .on_toggle(move |shell: &mut MainShell, on| {
            shell.dispatch(edited(LauncherEdit::Switched(which, on)));
        })
        .into()
}

pub(super) fn submit(shell: &mut MainShell) {
    shell.dispatch(Message::Launcher(LauncherMessage::Submitted));
}

pub(super) fn edited(edit: LauncherEdit) -> Message {
    Message::Launcher(LauncherMessage::Edited(edit))
}

fn text_line(editing: &LauncherEditing, which: LauncherText) -> Element<MainShell> {
    line(&editing.launcher[which], "", LauncherField::Text(which))
}

pub(super) fn line(value: &str, hint: &str, into: LauncherField) -> Element<MainShell> {
    text_input(value)
        .placeholder(hint)
        .on_change(move |shell: &mut MainShell, value| {
            shell.dispatch(edited(LauncherEdit::Written(into.clone(), value)));
        })
        .on_submit(submit)
        .width(fill())
        .into()
}

/// 说明和出错的原因可能长，写不下就换行。
fn note(words: String, tone: Tone) -> Element<MainShell> {
    paragraph(words).size(TextSize::Caption).tone(tone).into()
}

/// 能打字，也能按「选择…」从别的窗口里挑。
pub(super) fn picked(input: Element<MainShell>, choose: Message) -> Element<MainShell> {
    let choose = button(tr!("Choose..."))
        .on_press(move |shell: &mut MainShell| shell.dispatch(choose.clone()));
    row![input, choose].gap(6.0).align(Align::Center).into()
}

pub(super) fn pick(pick: LauncherPick) -> Message {
    Message::Launcher(LauncherMessage::PickRequested(pick))
}

/// 改图标的名字时，找到了就淡过去，找不到、没写是通用的那个。
fn picture(shell: &MainShell, editing: &LauncherEditing) -> Element<MainShell> {
    let generic = || {
        container(icon(shell.pictures.symbol(IconSymbol::Monitor)).size(SYMBOL_ICON))
            .center()
            .width(LAUNCHER_ICON)
            .height(LAUNCHER_ICON)
            .into()
    };
    let written = written_icon(&editing.launcher[LauncherText::Icon]);
    let shown: Element<MainShell> = match &written {
        Some(written) => shell.pictures.chosen_icon(written, LAUNCHER_ICON, generic),
        None => generic(),
    };
    swap(shown.key(written.is_some())).crossfading().into()
}

fn trouble(editing: &LauncherEditing) -> Option<String> {
    if let Some(unknown) = &editing.unknown_type {
        return Some(tr!(
            "“%1” is not a known file type. Enter an ending like .png, or a type like image/png.",
            unknown
        ));
    }
    if let Some(problem) = editing.problem() {
        return Some(match problem {
            LauncherProblem::NameMissing => tr!("Enter a name."),
            LauncherProblem::CommandMissing => tr!("Enter the command to run."),
            LauncherProblem::CommandUnreadable(reason) => {
                tr!("The command can't be run: %1", reason)
            }
            LauncherProblem::EnvironmentUnreadable => {
                tr!("Write environment variables as NAME=value, separated by spaces.")
            }
            LauncherProblem::AddressInvalid => {
                tr!("Enter a full address, like https://example.com")
            }
            LauncherProblem::ShortcutNameMissing => tr!("Give the shortcut a name."),
            LauncherProblem::ShortcutCommandMissing(name) => {
                tr!("Enter the command that “%1” runs.", name)
            }
            LauncherProblem::ShortcutCommandUnreadable(name, reason) => {
                tr!("The command of “%1” can't be run: %2", name, reason)
            }
        });
    }
    match &editing.progress {
        LauncherSaving::Failed(error) => Some(tr!("Could not save: %1", error)),
        LauncherSaving::Editing | LauncherSaving::Saving => None,
    }
}

#[cfg(test)]
#[path = "launcher_editor_tests.rs"]
pub(super) mod tests;
