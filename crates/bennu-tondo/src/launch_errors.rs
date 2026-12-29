//! 别的程序没开成时给人看的话。

use bennu_localization::tr;
use desktop_linux::{CommandProblem, OpenError, UrlOpenError};

pub fn open_error_text(error: &OpenError) -> String {
    match error {
        OpenError::Runtime(error) => error.to_string(),
        OpenError::NoDefaultApplication { mime_type, .. } => {
            tr!("This kind of file has no default program (%1)", mime_type)
        }
        OpenError::ApplicationUnavailable { desktop_id } => {
            tr!("%1 is no longer installed", desktop_id)
        }
        OpenError::InvalidCommand { problem, .. } => match problem {
            CommandProblem::Unreadable(error) => tr!("The command cannot be read: %1", error),
            CommandProblem::ProgramNotFound(program) => {
                tr!("Could not find the program “%1”", program)
            }
        },
        OpenError::Launch {
            application,
            reason,
        } => tr!("Could not start %1: %2", application, reason),
        OpenError::DefaultNotSaved {
            application,
            mime_type,
            reason,
        } => tr!(
            "Opened with %1, which could not be made the default for this kind of file (%2): %3",
            application,
            mime_type,
            reason
        ),
        OpenError::TerminalUnavailable { application, .. } => tr!(
            "%1 needs a terminal and none was found. Choose one in the settings.",
            application
        ),
        OpenError::TerminalDirectoryUnavailable { .. } => {
            tr!("No terminal was found. Choose one in the settings.")
        }
        OpenError::TerminalSpawn { source, .. } => tr!("Could not start the terminal: %1", source),
    }
}

pub fn url_open_error_text(error: &UrlOpenError) -> String {
    match error {
        UrlOpenError::Spawn { source, .. } => tr!("Could not start %1: %2", "xdg-open", source),
        UrlOpenError::Failed { url, .. } => tr!("No program could open %1", url),
    }
}
