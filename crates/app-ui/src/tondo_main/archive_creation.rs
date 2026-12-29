//! 压缩：名字（下面一行说要建出来的文件，不行时说为什么）、格式、压缩程度、分卷、密码。
//! 没装的工具要的格式点了不换（状态机不接），下面一句说缺什么。

use file_core::{ArchiveFormat, ExternalTool};
use tondo_ui::{
    button, column, container, gathering, password_input, reveal, row, segmented, select, text,
    text_input, unfold, Align, Element,
};

use super::dialogs::{cancel, error, field, framed, hint};
use super::MainShell;
use crate::app::archive_creation::{
    archive_compression_level_label, archive_format_label, ArchiveCreationMessage,
    ArchiveCreationState, ArchiveVolumeChoice, ARCHIVE_COMPRESSION_LEVELS, ARCHIVE_FORMATS,
    ARCHIVE_VOLUME_CHOICES,
};
use crate::app::archive_password::ArchivePasswordDraft;
use crate::app::asks::{into_subtitle, path_name};
use crate::model::Message;

pub(super) const WIDTH: f32 = 480.0;
/// 自定义分卷大小的输入框：放得下六位数。
const CUSTOM_VOLUME_WIDTH: f32 = 96.0;

pub(super) fn archive_creation(state: &ArchiveCreationState) -> Element<MainShell> {
    let name = text_input(state.file_name())
        .placeholder(tr!("Archive name"))
        .focused(true)
        .on_change(|shell: &mut MainShell, name| {
            shell.dispatch(send(ArchiveCreationMessage::NameChanged(name)));
        })
        .on_submit(submit);
    // 名字下面：要建出来的文件名（分卷时是第一卷）；名字、分卷大小不行时换成原因。
    let note = match (state.validation_error(), state.creation_request()) {
        (Some(problem), _) => error(problem.to_owned()),
        (None, Err(problem)) => error(problem),
        (None, Ok(request)) => hint(tr!("Creates %1", path_name(&request.first_file()))),
    };
    let body = vec![
        field(tr!("Name"), column![name, note].gap(6.0).into()),
        field(tr!("Format"), formats(state)),
        field(tr!("Compression"), compression(state)),
        field(tr!("Split"), volumes(state)),
        field(tr!("Password"), password(state)),
    ];
    let label = match state.is_checking_target() {
        true => tr!("Checking..."),
        false => tr!("Create"),
    };
    let mut create = button(label).primary();
    if state.can_submit() {
        create = create.on_press(submit);
    }
    framed(
        tr!("Create Archive"),
        Some(sources_into_target(state)),
        body,
        vec![cancel(), create.into()],
    )
}

fn send(message: ArchiveCreationMessage) -> Message {
    Message::ArchiveCreation(message)
}

fn submit(shell: &mut MainShell) {
    shell.dispatch(send(ArchiveCreationMessage::Submitted));
}

/// 格式：没装 7-Zip 时 zip、7z 下面说怎么装（能复制装的命令）；tar.xz、tar.zst 缺小工具时提一句缺哪个。
fn formats(state: &ArchiveCreationState) -> Element<MainShell> {
    let chosen = ARCHIVE_FORMATS
        .iter()
        .position(|format| *format == state.format())
        .expect("选着的格式在列着的里面");
    let choices = segmented(
        ARCHIVE_FORMATS
            .iter()
            .map(|format| archive_format_label(*format)),
        chosen,
    )
    .on_select(|shell: &mut MainShell, index| {
        shell.dispatch(send(ArchiveCreationMessage::FormatSelected(
            ARCHIVE_FORMATS[index],
        )));
    });
    let mut control: Vec<Element<MainShell>> = vec![choices.into()];
    let small_tools: Vec<String> = ARCHIVE_FORMATS
        .iter()
        .filter(|format| !state.format_available(**format))
        .filter_map(|format| format.required_tool())
        .filter(|tool| *tool != ExternalTool::SevenZip)
        .map(|tool| tr!("Needs %1", tool.to_string()))
        .collect();
    if !small_tools.is_empty() {
        control.push(hint(small_tools.join(" · ")).key("小工具"));
    }
    if !state.format_available(ArchiveFormat::Zip) {
        match ExternalTool::SevenZip.install_command() {
            Some(command) => {
                control.push(hint(tr!(
                    "zip and 7z need 7-Zip. Install it with: %1",
                    command
                )));
                control.push(
                    button(tr!("Copy Command"))
                        .on_press(|shell: &mut MainShell| {
                            shell
                                .dispatch(send(ArchiveCreationMessage::CopySevenZipInstallCommand));
                        })
                        .into(),
                );
            }
            None => control.push(hint(tr!(
                "zip and 7z need 7-Zip. Install it with your system's package manager."
            ))),
        }
    }
    gathering(control).gap(6.0).into()
}

fn compression(state: &ArchiveCreationState) -> Element<MainShell> {
    let chosen = ARCHIVE_COMPRESSION_LEVELS
        .iter()
        .position(|level| *level == state.compression_level())
        .expect("选着的程度在列着的里面");
    segmented(
        ARCHIVE_COMPRESSION_LEVELS
            .iter()
            .map(|level| archive_compression_level_label(*level)),
        chosen,
    )
    .on_select(|shell: &mut MainShell, index| {
        shell.dispatch(send(ArchiveCreationMessage::CompressionLevelSelected(
            ARCHIVE_COMPRESSION_LEVELS[index],
        )));
    })
    .into()
}

/// 分卷：下拉框选大小，选「自定义」时旁边填每卷多少 MB。tar 不能分，只说一句。
fn volumes(state: &ArchiveCreationState) -> Element<MainShell> {
    if !state.volumes_supported() {
        return hint(tr!("tar archives cannot be split."));
    }
    let chosen = ARCHIVE_VOLUME_CHOICES
        .iter()
        .position(|choice| *choice == state.volume_choice())
        .expect("选着的分卷在列着的里面");
    let choices = select(
        ARCHIVE_VOLUME_CHOICES.iter().map(ToString::to_string),
        chosen,
    )
    .on_select(|shell: &mut MainShell, index| {
        shell.dispatch(send(ArchiveCreationMessage::VolumeChoiceSelected(
            ARCHIVE_VOLUME_CHOICES[index],
        )));
    });
    let custom = (state.volume_choice() == ArchiveVolumeChoice::Custom).then(|| {
        let size = text_input(state.custom_volume())
            .on_change(|shell: &mut MainShell, mebibytes| {
                shell.dispatch(send(ArchiveCreationMessage::CustomVolumeChanged(mebibytes)));
            })
            .on_submit(submit)
            .width(CUSTOM_VOLUME_WIDTH);
        let size = container(size).named(tr!("Size"));
        row![size, text("MB")].gap(8.0).align(Align::Center).into()
    });
    row![choices, reveal(custom).gap(8.0)].into()
}

fn password(state: &ArchiveCreationState) -> Element<MainShell> {
    let mut input = password_input(state.password().as_str()).placeholder(tr!("Optional password"));
    let supported = state.password_supported();
    if supported {
        input = input
            .on_change(|shell: &mut MainShell, password| {
                shell.dispatch(send(ArchiveCreationMessage::PasswordChanged(
                    ArchivePasswordDraft::new(password),
                )));
            })
            .on_submit(submit);
    }
    let unsupported = (!supported).then(|| hint(tr!("tar archives do not support passwords.")));
    column![input, unfold(unsupported).gap(6.0)].into()
}

fn sources_into_target(state: &ArchiveCreationState) -> String {
    let sources = match state.sources() {
        [] => tr!("No selected items"),
        [source] => path_name(source),
        sources => tr!("%1 items", sources.len()),
    };
    into_subtitle(&sources, state.target_directory())
}
