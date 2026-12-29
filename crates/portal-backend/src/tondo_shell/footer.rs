//! 确认栏：调用方给的选项（下拉、勾选），解锁加密分区的表单，交出去之前处理文件的状态，覆盖确认，最下面一行是
//! 保存的文件名（或选照片时的两个勾选）、过滤规则、取消和确认。

use bennu_localization::tr;
use bennu_ui_types::window;
use tondo_ui::{
    button, checkbox, container, fill, gathering, paragraph, progress_ring, row, select, space,
    text, text_input, tooltip, Align, Corner, Edges, Element, Tone,
};

use super::PortalShell;
use crate::picker_request::PickerKind;
use crate::picker_session::conversion::{ImageSize, PhotoLocation, SHRUNK_LONG_EDGE};
use crate::picker_session::{PickerSession, SessionMessage};
use crate::task::PortalField;

const SPINNER: f32 = 14.0;

pub(super) fn footer(
    shell: &PortalShell,
    portal: window::Id,
    session: &PickerSession,
) -> Element<PortalShell> {
    let send = move |message: SessionMessage| {
        move |shell: &mut PortalShell| shell.session_message(portal, message.clone())
    };
    let mut parts: Vec<Element<PortalShell>> = Vec::new();
    parts.extend(choices(portal, session));
    if let Some(unlock) = &session.sidebar().unlock {
        parts.push(unlock_form(portal, unlock).key("解锁"));
    }
    parts.extend(conversion_status(session));
    parts.extend(overwrite_notice(portal, session).map(|notice| notice.key("覆盖")));
    parts.extend(
        session
            .save_problem()
            .map(|problem| notice(paragraph(problem.to_owned()).into()).key("存不了")),
    );

    let mut bar: Vec<Element<PortalShell>> = Vec::new();
    match session.kind() {
        PickerKind::SaveFile { .. } => bar.push(save_name(shell, portal, session)),
        // 调用方给的名字列表：只看，不能改。
        PickerKind::SaveFiles { default_names } => {
            let names = default_names
                .iter()
                .map(|name| name.to_string_lossy())
                .collect::<Vec<_>>()
                .join(", ");
            bar.push(text(names).tone(Tone::Muted).width(fill()).into());
        }
        PickerKind::OpenFile { .. } => {
            if session.offers_photo_options() {
                bar.push(
                    checkbox(
                        tr!("Remove the photo location"),
                        session.photo_location() == PhotoLocation::Remove,
                    )
                    .on_toggle(move |shell: &mut PortalShell, remove| {
                        let chosen = match remove {
                            true => PhotoLocation::Remove,
                            false => PhotoLocation::Keep,
                        };
                        shell.session_message(portal, SessionMessage::PhotoLocationChosen(chosen));
                    })
                    .into(),
                );
                bar.push(
                    tooltip(
                        checkbox(
                            tr!("Shrink large images"),
                            session.image_size() == ImageSize::Shrunk,
                        )
                        .on_toggle(move |shell: &mut PortalShell, shrink| {
                            let chosen = match shrink {
                                true => ImageSize::Shrunk,
                                false => ImageSize::Original,
                            };
                            shell.session_message(portal, SessionMessage::ImageSizeChosen(chosen));
                        }),
                        tr!(
                            "Images longer than %1 pixels are handed over as smaller copies; the originals stay as they are",
                            SHRUNK_LONG_EDGE
                        ),
                    )
                    .into(),
                );
            }
            bar.push(space(fill(), 0).into());
        }
    }
    // 过滤规则只在多于一条时让人挑；一条、没有时只随回复交回。
    let filters = session.filters();
    if filters.len() > 1 {
        let active = session.active_filter_label();
        // 调用方给的当前规则不在列表里时（名字对不上）先指着第一条，回复里照样交回调用方给的那条。
        let chosen = filters
            .iter()
            .position(|rule| rule.name == active)
            .unwrap_or(0);
        let pick = select(filters.iter().map(|rule| rule.name.clone()), chosen).on_select(
            move |shell: &mut PortalShell, rule| {
                shell.session_message(portal, SessionMessage::FilterSelected { rule });
            },
        );
        bar.push(container(pick).named(tr!("File types")).into());
    }
    bar.push(
        button(tr!("Cancel"))
            .on_press(send(SessionMessage::DismissPressed))
            .into(),
    );
    let mut confirm = button(session.accept_button_label()).primary();
    if session.can_confirm() {
        confirm = confirm.on_press(send(SessionMessage::ConfirmPressed));
    }
    bar.push(confirm.into());
    parts.push(row(bar).gap(8.0).align(Align::Center).width(fill()).into());

    container(gathering(parts).gap(8.0))
        .padding(Edges::symmetric(10.0, 12.0))
        .width(fill())
        .into()
}

fn save_name(
    shell: &PortalShell,
    portal: window::Id,
    session: &PickerSession,
) -> Element<PortalShell> {
    let request_path = session.request_path().to_owned();
    let name = session.name_input();
    let focus = shell.field_focus(&request_path, PortalField::SaveName, name);
    // 保存窗一打开就能打名字：拿到焦点，选中主名，扩展名留着。
    let selected = focus.select.clone().unwrap_or_else(|| stem_range(name));
    let mut field = text_input(name)
        .placeholder(tr!("File name"))
        .autofocus()
        .on_focus(move |shell: &mut PortalShell, focused| {
            shell.field_focused(&request_path, PortalField::SaveName, focused);
        })
        .on_change(move |shell: &mut PortalShell, value| {
            shell.session_message(portal, SessionMessage::NameInputChanged(value));
        })
        .on_submit(move |shell: &mut PortalShell| {
            shell.session_message(portal, SessionMessage::ConfirmPressed);
        })
        .select_on_focus(selected)
        .width(fill());
    if focus.select.is_some() {
        field = field.focused(true);
    }
    field.into()
}

/// 名字框里主名在哪（`报告.pdf` 的 `报告`）；写着路径时是最后那一段的，前面的文件夹不算名字。
fn stem_range(name: &str) -> std::ops::Range<usize> {
    let start = name.rfind('/').map_or(0, |slash| slash + 1);
    let stem = file_core::entry_stem(&name[start..], file_core::EntryNameKind::File);
    start..start + stem.len()
}

/// 调用方给的选项：每个一行，有选项的是下拉，没有的（协议的真假形态）是勾选。
fn choices(portal: window::Id, session: &PickerSession) -> Vec<Element<PortalShell>> {
    session
        .choices()
        .iter()
        .map(|choice| {
            let id = choice.id.clone();
            let control: Element<PortalShell> = if choice.options.is_empty() {
                checkbox("", choice.selected == "true")
                    .on_toggle(move |shell: &mut PortalShell, on| {
                        let value = match on {
                            true => "true",
                            false => "false",
                        };
                        shell.session_message(
                            portal,
                            SessionMessage::ChoiceSelected {
                                id: id.clone(),
                                value: value.to_owned(),
                            },
                        );
                    })
                    .into()
            } else {
                let values: Vec<String> = choice
                    .options
                    .iter()
                    .map(|(value, _)| value.clone())
                    .collect();
                // 调用方给的初值不在选项里时照样保留着回传，这里先指着第一项。
                let selected = values
                    .iter()
                    .position(|value| *value == choice.selected)
                    .unwrap_or(0);
                select(
                    choice.options.iter().map(|(_, label)| label.clone()),
                    selected,
                )
                .on_select(move |shell: &mut PortalShell, index| {
                    shell.session_message(
                        portal,
                        SessionMessage::ChoiceSelected {
                            id: id.clone(),
                            value: values[index].clone(),
                        },
                    );
                })
                .into()
            };
            let control = container(control).named(choice.label.clone());
            row![text(choice.label.as_str()), space(fill(), 0), control]
                .gap(10.0)
                .align(Align::Center)
                .width(fill())
                .into()
        })
        .collect()
}

/// 解锁加密分区：放在确认栏上方（选择窗没有模态框）。
fn unlock_form(
    portal: window::Id,
    unlock: &bennu_sidebar::EncryptedUnlock,
) -> Element<PortalShell> {
    let busy = unlock.is_unlocking();
    let mut passphrase = tondo_ui::password_input(unlock.passphrase().as_str())
        .placeholder(tr!("Password"))
        .width(fill());
    let mut remember = checkbox(tr!("Remember password"), unlock.remembers());
    if !busy {
        passphrase = passphrase
            .on_change(move |shell: &mut PortalShell, text| {
                shell.session_message(
                    portal,
                    SessionMessage::UnlockPassphraseChanged(bennu_sidebar::Passphrase::new(text)),
                );
            })
            .on_submit(move |shell: &mut PortalShell| {
                shell.session_message(portal, SessionMessage::UnlockSubmitted);
            });
        remember = remember.on_toggle(move |shell: &mut PortalShell, on| {
            shell.session_message(portal, SessionMessage::UnlockRememberToggled(on));
        });
    }
    let mut submit = button(match busy {
        true => tr!("Unlocking..."),
        false => tr!("Unlock"),
    })
    .primary();
    if unlock.can_submit() {
        submit = submit.on_press(move |shell: &mut PortalShell| {
            shell.session_message(portal, SessionMessage::UnlockSubmitted);
        });
    }
    let cancel = button(tr!("Cancel")).on_press(move |shell: &mut PortalShell| {
        shell.session_message(portal, SessionMessage::UnlockCancelled);
    });
    let mut form = vec![
        text(unlock.title()).into(),
        row![passphrase, remember, cancel, submit]
            .gap(10.0)
            .align(Align::Center)
            .into(),
    ];
    if let Some(problem) = unlock.problem() {
        let problem = paragraph(problem.to_owned()).tone(Tone::Danger);
        form.push(Element::from(problem).key("出错"));
    }
    container(gathering(form).gap(6.0))
        .padding(Edges::symmetric(8.0, 12.0))
        .background(Tone::Raised)
        .corner(Corner::Control)
        .width(fill())
        .into()
}

/// 交出去之前处理文件：处理中写到第几个并转圈；上次失败写原因；选中的里面有要先转换的写一句提示。
fn conversion_status(session: &PickerSession) -> Option<Element<PortalShell>> {
    if let Some((finished, total)) = session.conversion_progress() {
        let status = row![
            progress_ring(None).size(SPINNER),
            text(tr!(
                "Preparing %1 of %2...",
                (finished + 1).min(total),
                total
            )),
        ];
        let status = status.gap(8.0).align(Align::Center);
        return Some(Element::from(status).key("在转换"));
    }
    if let Some(reason) = session.conversion_failure() {
        return Some(notice(text(reason.to_owned()).into()).key("没转成"));
    }
    let first = session.first_conversion()?;
    let first = first.extension().to_ascii_uppercase();
    let first = text(tr!("Selected files will be converted to %1 first", first));
    Some(Element::from(first.tone(Tone::Muted)).key("要转换"))
}

/// 要覆盖已有的文件：问一句，能换个名字（多个时只写有几个）。
fn overwrite_notice(portal: window::Id, session: &PickerSession) -> Option<Element<PortalShell>> {
    let targets = session.overwrite_targets();
    let (question, decline) = match targets {
        [] => return None,
        [target] => (
            tr!(
                "“%1” already exists. Overwrite it?",
                target
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| target.display().to_string())
            ),
            tr!("Choose Another Name"),
        ),
        _ => (
            tr!("%1 files already exist. Overwrite them?", targets.len()),
            tr!("Cancel"),
        ),
    };
    Some(notice(
        row![
            text(question).width(fill()),
            button(decline).on_press(move |shell: &mut PortalShell| {
                shell.session_message(portal, SessionMessage::OverwriteDeclined);
            }),
        ]
        .gap(10.0)
        .align(Align::Center)
        .into(),
    ))
}

/// 要人留意的一条（出错、要覆盖）：淡红底。
fn notice(content: Element<PortalShell>) -> Element<PortalShell> {
    container(content)
        .padding(Edges::symmetric(8.0, 12.0))
        .background(Tone::DangerSoft)
        .corner(Corner::Control)
        .width(fill())
        .into()
}

#[cfg(test)]
mod tests {
    use super::stem_range;

    #[test]
    fn the_stem_of_a_typed_path_is_that_of_its_last_part() {
        for (name, stem) in [
            ("报告.pdf", "报告"),
            ("照片/1.png", "1"),
            ("~/照片.旧/合影.tar.gz", "合影.tar"),
            ("照片/", ""),
            ("", ""),
        ] {
            assert_eq!(&name[stem_range(name)], stem, "{name}");
        }
    }
}
