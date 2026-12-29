//! 设置、记录存不下、读不出时的话。

use bennu_localization::io_error_text;
use bennu_state::StoreError;

pub(crate) fn store_error_text(error: StoreError) -> String {
    match error {
        StoreError::Io(error) => io_error_text(&error),
        StoreError::CannotOpen(_) => {
            tr!("the file with your settings cannot be opened; check its permissions")
        }
        StoreError::Sqlite(_) | StoreError::Json(_) => error.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_settings_file_that_cannot_be_opened_is_told_in_plain_words() {
        let folder = tempfile::tempdir().unwrap();
        let error = rusqlite::Connection::open(folder.path()).unwrap_err();
        assert_eq!(
            store_error_text(error.into()),
            tr!("the file with your settings cannot be opened; check its permissions")
        );
    }
}
