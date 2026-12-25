//! 改东西的几处：文件区的右键菜单、行里的改名框、新建文件夹按钮下面的起名框。规则都在会话里，
//! 这里只画、把按了什么交回去。

use bennu_localization::tr;
use bennu_theme::icons::IconSymbol;
use bennu_tondo::search_marks::{led, marked, snippet_spans};
use bennu_ui_types::window;
use file_core::DirectoryEntry;
use tondo_ui::{
    button, column, context_menu, folded_input, icon_button, in_place, menu_item, popover,
    rich_text, row, separator, text, text_input, tooltip, unfold, Align, Element, List, MenuItem,
    TextSize, Tone,
};

use super::PortalShell;
use crate::picker_session::{PickerSession, SessionMessage};
use crate::task::PortalField;

const NEW_FOLDER_FIELD_WIDTH: f32 = 220.0;
/// 改名框最宽多宽，再长就折行（和主窗口一样）。
const RENAME_WIDTH: f32 = 320.0;

/// 在 `list` 上按右键（或者按菜单键）弹出的菜单。
pub(super) fn with_file_menu(portal: window::Id, list: List<PortalShell>) -> Element<PortalShell> {
    let menu = context_menu(list, move |shell: &PortalShell| file_menu(shell, portal));
    menu.on_close(move |shell: &mut PortalShell| {
        shell.session_message(portal, SessionMessage::MenuClosed);
    })
    .into()
}

fn file_menu(shell: &PortalShell, portal: window::Id) -> Vec<MenuItem<PortalShell>> {
    let Some(session) = shell.daemon.windows.get(&portal) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    let mut section = None;
    for item in session.menu_items() {
        if section.is_some_and(|section| section != item.section) {
            items.push(separator());
        }
        section = Some(item.section);
        let action = item.action;
        items.push(
            menu_item(item.label)
                .icon(shell.pictures.symbol(item.icon))
                .checked(item.checked)
                .on_press(move |shell: &mut PortalShell| {
                    shell.session_message(portal, SessionMessage::MenuActionChosen(action));
                }),
        );
    }
    items
}

/// 画着条目名字的 `name`；正在改名时改名框浮在它上面（回车改、Esc 收起，改不成时下面一行写原因）。框比名字宽时按
/// `align` 往一边、往两边长。
pub(super) fn renamable(
    shell: &PortalShell,
    portal: window::Id,
    session: &PickerSession,
    entry: &DirectoryEntry,
    align: Align,
    name: impl Into<Element<PortalShell>>,
) -> Element<PortalShell> {
    let name = in_place(name).align(align);
    let Some(draft) = session
        .rename_draft()
        .filter(|draft| draft.path == entry.path())
    else {
        return name.into();
    };
    let request_path = session.request_path().to_owned();
    let focus = shell.field_focus(&request_path, PortalField::Rename, &draft.name);
    let mut input = folded_input(draft.name.as_str(), RENAME_WIDTH)
        .on_focus(move |shell: &mut PortalShell, focused| {
            shell.field_focused(&request_path, PortalField::Rename, focused);
        })
        .on_change(move |shell: &mut PortalShell, name| {
            shell.session_message(portal, SessionMessage::RenameNameChanged(name));
        })
        .on_submit(move |shell: &mut PortalShell| {
            shell.session_message(portal, SessionMessage::RenameSubmitted);
        })
        .on_cancel(move |shell: &mut PortalShell| {
            shell.session_message(portal, SessionMessage::RenameCancelled);
        });
    if let Some(range) = focus.select {
        input = input.focused(true).select_on_focus(range);
    }
    name.editing(input, draft.problem.clone()).into()
}

/// 列表、分栏里条目的名字：放不下时中间省略（扩展名留着）；是搜索结果时搜到的字加粗，搜到正文的下面多一行
/// 灰的摘要（`bennu_tondo::search_marks`，主窗口同一套）。
pub(super) fn entry_name(
    shell: &PortalShell,
    portal: window::Id,
    session: &PickerSession,
    entry: &DirectoryEntry,
    tone: Tone,
) -> Element<PortalShell> {
    let label = entry.name().to_string_lossy();
    let found = session.search_match(entry.path());
    let title = match found {
        Some(found) => rich_text(marked(&label, &found.name_highlights)),
        None => text(label.as_ref()).elide_middle(),
    };
    let title = renamable(
        shell,
        portal,
        session,
        entry,
        Align::Start,
        title.tone(tone),
    );
    let Some((found, snippet)) = found.and_then(|found| Some((found, found.snippet.as_ref()?)))
    else {
        return title;
    };
    let (shown, highlights) = led(snippet, &found.snippet_highlights);
    let quiet = match session.entry_selected(entry.path()) {
        true => Tone::OnAccentSoft,
        false => Tone::Muted,
    };
    let snippet = rich_text(snippet_spans(&shown, &highlights, quiet))
        .size(TextSize::Caption)
        .tone(quiet);
    column![title, snippet].gap(2.0).into()
}

/// 新建文件夹按钮，起名框从它下面弹出：名字框（回车建）和「创建」，名字用不了时下面一行写原因；点框外收起。
pub(super) fn new_folder_button(
    shell: &PortalShell,
    portal: window::Id,
    session: &PickerSession,
) -> Element<PortalShell> {
    let mut button_part = icon_button(shell.pictures.symbol(IconSymbol::FolderPlus))
        .toggled(session.new_folder_draft().is_some());
    if session.can_create_folder() {
        button_part = button_part.on_press(move |shell: &mut PortalShell| {
            shell.session_message(portal, SessionMessage::NewFolderStarted);
        });
    }
    let panel = session
        .new_folder_draft()
        .map(|draft| new_folder_panel(shell, portal, session, draft));
    popover(tooltip(button_part, tr!("New Folder")), panel)
        .on_dismiss(move |shell: &mut PortalShell| {
            shell.session_message(portal, SessionMessage::NewFolderCancelled);
        })
        .into()
}

fn new_folder_panel(
    shell: &PortalShell,
    portal: window::Id,
    session: &PickerSession,
    draft: &crate::picker_session::new_folder::NewFolderDraft,
) -> Element<PortalShell> {
    let request_path = session.request_path().to_owned();
    let focus = shell.field_focus(&request_path, PortalField::NewFolderName, &draft.name);
    let mut field = text_input(draft.name.as_str())
        .placeholder(tr!("New Folder"))
        .invalid(draft.problem.is_some())
        .on_focus(move |shell: &mut PortalShell, focused| {
            shell.field_focused(&request_path, PortalField::NewFolderName, focused);
        })
        .on_change(move |shell: &mut PortalShell, name| {
            shell.session_message(portal, SessionMessage::NewFolderNameChanged(name));
        })
        .on_submit(move |shell: &mut PortalShell| {
            shell.session_message(portal, SessionMessage::NewFolderSubmitted);
        })
        .on_cancel(move |shell: &mut PortalShell| {
            shell.session_message(portal, SessionMessage::NewFolderCancelled);
        })
        .width(NEW_FOLDER_FIELD_WIDTH);
    if let Some(range) = focus.select {
        field = field.focused(true).select_on_focus(range);
    }
    let mut create = button(tr!("Create")).primary();
    if !draft.creating {
        create = create.on_press(move |shell: &mut PortalShell| {
            shell.session_message(portal, SessionMessage::NewFolderSubmitted);
        });
    }
    let problem = draft.problem.clone();
    let problem = problem.map(|problem| text(problem).tone(Tone::Danger).into());
    column![
        row![field, create].gap(8.0).align(Align::Center),
        unfold(problem).gap(6.0),
    ]
    .into()
}
