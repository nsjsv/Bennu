use file_core::{ArchiveFormat, ExternalTool};
use iced::widget::{column, row};
use iced::{Alignment, Element, Length};

use crate::app::archive_creation::{
    archive_compression_level_label, archive_format_label, ArchiveCreationMessage,
    ArchiveCreationState, ArchiveVolumeChoice, ARCHIVE_COMPRESSION_LEVELS, ARCHIVE_FORMATS,
    ARCHIVE_VOLUME_CHOICES,
};
use crate::app::archive_password::ArchivePasswordDraft;
use crate::model::Message;
use bennu_preview::panel_text::readable_text;

use super::dialog::{self, Dialog};
use bennu_theme::controls::{dropdown, text_field};
use bennu_theme::controls::{normal_button, suggested_button};
use bennu_theme::controls::{segmented_choice_row, SegmentedChoice};

pub(super) fn archive_creation_panel(state: &ArchiveCreationState) -> Element<'_, Message> {
    let name_input = text_field(&tr!("Archive name"), state.file_name())
        .on_input(|name| Message::ArchiveCreation(ArchiveCreationMessage::NameChanged(name)))
        .on_submit(Message::ArchiveCreation(ArchiveCreationMessage::Submitted))
        .width(Length::Fill);
    // 名字下面：要建出来的文件名（分卷时是第一卷）；名字、分卷大小不行时换成原因。
    let name_note = match (state.validation_error(), state.creation_request()) {
        (Some(problem), _) => dialog::error(problem.to_owned()),
        (None, Err(problem)) => dialog::error(problem),
        (None, Ok(request)) => {
            dialog::hint(tr!("Creates %1", dialog::path_name(&request.first_file())))
        }
    };
    Dialog::new(
        tr!("Create Archive"),
        dialog::fields(vec![
            dialog::field(tr!("Name"), column![name_input, name_note].spacing(6)),
            dialog::field(tr!("Format"), archive_format_buttons(state)),
            dialog::field(tr!("Compression"), archive_compression_buttons(state)),
            dialog::field(tr!("Split"), archive_volume_control(state)),
            archive_password_input(state),
        ]),
    )
    .subtitle(sources_into_target(state))
    .actions(archive_creation_actions(state))
    .into()
}

fn archive_format_buttons(state: &ArchiveCreationState) -> Element<'_, Message> {
    let choices = segmented_choice_row(
        ARCHIVE_FORMATS
            .iter()
            .copied()
            .map(|format| SegmentedChoice {
                label: archive_format_label(format),
                selected: format == state.format(),
                message: state
                    .format_available(format)
                    .then_some(Message::ArchiveCreation(
                        ArchiveCreationMessage::FormatSelected(format),
                    )),
                // zip、7z 缺 7-Zip 时下面有整段说明；tar.xz、tar.zst 缺的是小工具，提示一句。
                tooltip: format
                    .required_tool()
                    .filter(|tool| {
                        *tool != ExternalTool::SevenZip && !state.format_available(format)
                    })
                    .map(|tool| tr!("Needs %1", tool.to_string())),
            })
            .collect(),
    );
    if state.format_available(ArchiveFormat::Zip) {
        return choices;
    }
    // 没装 7-Zip：zip、7z 置灰，下面说明怎么装。
    let mut control = column![choices].spacing(6);
    match ExternalTool::SevenZip.install_command() {
        Some(command) => {
            control = control
                .push(dialog::hint(tr!(
                    "zip and 7z need 7-Zip. Install it with: %1",
                    command
                )))
                .push(normal_button(readable_text(tr!("Copy Command"))).on_press(
                    Message::ArchiveCreation(ArchiveCreationMessage::CopySevenZipInstallCommand),
                ));
        }
        None => {
            control = control.push(dialog::hint(tr!(
                "zip and 7z need 7-Zip. Install it with your system's package manager."
            )));
        }
    }
    control.into()
}

fn archive_compression_buttons(state: &ArchiveCreationState) -> Element<'_, Message> {
    segmented_choice_row(
        ARCHIVE_COMPRESSION_LEVELS
            .iter()
            .copied()
            .map(|level| SegmentedChoice {
                label: archive_compression_level_label(level),
                selected: level == state.compression_level(),
                message: Some(Message::ArchiveCreation(
                    ArchiveCreationMessage::CompressionLevelSelected(level),
                )),
                tooltip: None,
            })
            .collect(),
    )
}

/// 分卷：下拉框选大小，选「自定义」时旁边填每卷多少 MB。tar 不能分，只说一句。
fn archive_volume_control(state: &ArchiveCreationState) -> Element<'_, Message> {
    if !state.volumes_supported() {
        return dialog::hint(tr!("tar archives cannot be split."));
    }
    let choices = dropdown(
        ARCHIVE_VOLUME_CHOICES,
        Some(state.volume_choice()),
        |choice| Message::ArchiveCreation(ArchiveCreationMessage::VolumeChoiceSelected(choice)),
    );
    if state.volume_choice() != ArchiveVolumeChoice::Custom {
        return choices.into();
    }
    let size = text_field("", state.custom_volume())
        .on_input(|mebibytes| {
            Message::ArchiveCreation(ArchiveCreationMessage::CustomVolumeChanged(mebibytes))
        })
        .on_submit(Message::ArchiveCreation(ArchiveCreationMessage::Submitted))
        .width(Length::Fixed(CUSTOM_VOLUME_INPUT_WIDTH));
    row![choices, size, readable_text("MB".to_owned())]
        .spacing(8)
        .align_y(Alignment::Center)
        .into()
}

/// 自定义分卷大小的输入框：放得下六位数。
const CUSTOM_VOLUME_INPUT_WIDTH: f32 = 96.0;

fn archive_password_input(state: &ArchiveCreationState) -> Element<'_, Message> {
    let mut password_input = text_field(&tr!("Optional password"), state.password().as_str())
        .secure(true)
        .width(Length::Fill);
    if state.password_supported() {
        password_input = password_input
            .on_input(|password| {
                Message::ArchiveCreation(ArchiveCreationMessage::PasswordChanged(
                    ArchivePasswordDraft::new(password),
                ))
            })
            .on_submit(Message::ArchiveCreation(ArchiveCreationMessage::Submitted));
    }
    let mut control = column![password_input].spacing(6);
    if !state.password_supported() {
        control = control.push(dialog::hint(tr!("tar archives do not support passwords.")));
    }
    dialog::field(tr!("Password"), control)
}

fn archive_creation_actions(state: &ArchiveCreationState) -> Vec<Element<'_, Message>> {
    let create_label = if state.is_checking_target() {
        tr!("Checking...")
    } else {
        tr!("Create")
    };
    vec![
        normal_button(readable_text(tr!("Cancel")))
            .on_press(Message::DismissFloating)
            .into(),
        suggested_button(readable_text(create_label))
            .on_press_maybe(
                state
                    .can_submit()
                    .then_some(Message::ArchiveCreation(ArchiveCreationMessage::Submitted)),
            )
            .into(),
    ]
}

fn sources_into_target(state: &ArchiveCreationState) -> String {
    let sources = match state.sources() {
        [] => tr!("No selected items"),
        [source] => dialog::path_name(source),
        sources => tr!("%1 items", sources.len()),
    };
    dialog::into_subtitle(&sources, state.target_directory())
}
