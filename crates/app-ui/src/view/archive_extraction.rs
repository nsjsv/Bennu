use iced::{Element, Length};

use super::dialog::{self, Dialog};
use crate::app::archive_extraction::{
    ArchiveExtractionMessage, ArchiveExtractionState, ArchiveJob,
};
use crate::app::archive_password::ArchivePasswordDraft;
use crate::model::Message;
use bennu_preview::panel_text::readable_text;
use bennu_theme::controls::text_field;
use bennu_theme::controls::{normal_button, suggested_button};

/// 解压、检查之前问密码的框（打得开的不弹）。
pub(super) fn archive_extraction_panel(state: &ArchiveExtractionState) -> Element<'_, Message> {
    let status = if state.is_checking_password() {
        tr!("Checking password...")
    } else {
        tr!("Enter the archive password to continue.")
    };
    let mut body = dialog::fields(vec![dialog::hint(status), archive_password_input(state)]);
    if let Some(problem) = state.validation_error() {
        body = body.push(dialog::error(problem.to_owned()));
    }
    let (title, subtitle) = match state.job() {
        ArchiveJob::Extract(request) => (
            tr!("Extract Archive"),
            dialog::into_subtitle(
                &dialog::path_name(&request.archive),
                &request.landing_directory,
            ),
        ),
        ArchiveJob::Check(request) => (tr!("Check Archive"), dialog::path_name(&request.archive)),
    };
    Dialog::new(title, body)
        .subtitle(subtitle)
        .actions(archive_extraction_actions(state))
        .into()
}

fn archive_password_input(state: &ArchiveExtractionState) -> Element<'_, Message> {
    archive_password_input_field(
        state.password(),
        !state.is_checking_password(),
        |password| Message::ArchiveExtraction(ArchiveExtractionMessage::PasswordChanged(password)),
        Message::ArchiveExtraction(ArchiveExtractionMessage::Submitted),
    )
}

/// 整包解压与成员密码弹窗共享的密码输入框:同一套样式与提交行为,
/// 消息由调用方闭包各自包装,避免两处弹窗各抄一份输入框。
pub(super) fn archive_password_input_field(
    draft: &ArchivePasswordDraft,
    editable: bool,
    on_changed: impl Fn(ArchivePasswordDraft) -> Message + 'static,
    on_submitted: Message,
) -> Element<'_, Message> {
    let mut password_input = text_field(&tr!("Password"), draft.as_str())
        .secure(true)
        .width(Length::Fill);
    if editable {
        password_input = password_input
            .on_input(move |password| on_changed(ArchivePasswordDraft::new(password)))
            .on_submit(on_submitted);
    }

    dialog::field(tr!("Password"), password_input)
}

fn archive_extraction_actions(state: &ArchiveExtractionState) -> Vec<Element<'_, Message>> {
    let submit_label = match (state.is_checking_password(), state.job()) {
        (true, _) => tr!("Checking..."),
        (false, ArchiveJob::Extract(_)) => tr!("Extract"),
        (false, ArchiveJob::Check(_)) => tr!("Check"),
    };
    vec![
        normal_button(readable_text(tr!("Cancel")))
            .on_press(Message::DismissFloating)
            .into(),
        suggested_button(readable_text(submit_label))
            .on_press_maybe(
                (!state.is_checking_password()).then_some(Message::ArchiveExtraction(
                    ArchiveExtractionMessage::Submitted,
                )),
            )
            .into(),
    ]
}
