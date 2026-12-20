
use crate::network_connections::{
    NetworkConnectionEditorMode, NetworkConnectionEditorState, };


pub(crate) fn editor_title(mode: NetworkConnectionEditorMode) -> String {
    match mode {
        NetworkConnectionEditorMode::Add => tr!("Add Network Connection"),
        NetworkConnectionEditorMode::Edit => tr!("Edit Network Connection"),
        NetworkConnectionEditorMode::Connect => tr!("Connect Network Location"),
    }
}

pub(crate) fn editor_primary_action_label(editor: &NetworkConnectionEditorState) -> String {
    match editor.mode {
        NetworkConnectionEditorMode::Connect => tr!("Connect"),
        NetworkConnectionEditorMode::Add | NetworkConnectionEditorMode::Edit
            if editor.password_is_filled() =>
        {
            tr!("Save & Connect")
        }
        NetworkConnectionEditorMode::Add | NetworkConnectionEditorMode::Edit => tr!("Save"),
    }
}

