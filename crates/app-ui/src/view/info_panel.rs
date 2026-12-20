
use crate::info_panel::InfoField;

pub(crate) fn info_field_label(field: InfoField) -> String {
    match field {
        InfoField::Type => tr!("Type"),
        InfoField::Tags => tr!("Tags"),
        InfoField::Size => tr!("Size"),
        InfoField::DiskSize => tr!("Size on disk"),
        InfoField::Location => tr!("Location"),
        InfoField::LinkTarget => tr!("Points to"),
        InfoField::Modified => tr!("Modified"),
        InfoField::Created => tr!("Created"),
        InfoField::Accessed => tr!("Accessed"),
        InfoField::StatusChanged => tr!("Status Changed"),
        InfoField::Permissions => tr!("Permissions"),
        InfoField::Owner => tr!("Owner"),
        InfoField::Details => tr!("Details"),
        InfoField::Pages => tr!("Pages"),
    }
}

