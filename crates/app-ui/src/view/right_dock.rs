
use crate::right_dock::DockPanel;

pub(crate) fn dock_panel_label(panel: DockPanel) -> String {
    match panel {
        DockPanel::Preview => tr!("Preview"),
        DockPanel::Info => tr!("Info"),
        DockPanel::TaskLog => tr!("Tasks"),
        DockPanel::QuickActions => tr!("Quick Actions"),
        DockPanel::FolderTree => tr!("Folders"),
    }
}

