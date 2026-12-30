//! 在桌面的搜索框里选中一条以后。

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use bennu_localization::tr;
use desktop_linux::{
    file_uris, open_path, parse_file_uri_list, publish_desktop_notification, LaunchContext,
    TerminalChoice, FILE_MANAGER1_OBJECT_PATH, FILE_MANAGER_ACTIVATION_BUS_NAME,
    FILE_MANAGER_ACTIVATION_OBJECT_PATH,
};
use file_core::mime::MimeDatabase;

pub(crate) struct Opening {
    connection: zbus::Connection,
    terminal: TerminalChoice,
    /// 桌面在打开之前单独给的激活令牌，用一次。
    token: Mutex<Option<String>>,
}

impl Opening {
    pub(crate) fn new(connection: zbus::Connection, terminal: TerminalChoice) -> Self {
        Self {
            connection,
            terminal,
            token: Mutex::new(None),
        }
    }

    pub(crate) fn use_token(&self, token: String) {
        *self.token.lock().expect("拿着锁时不会崩") = Some(token).filter(|token| !token.is_empty());
    }

    fn token(&self) -> Option<String> {
        self.token.lock().expect("拿着锁时不会崩").take()
    }

    /// 文件夹在 Bennu 里打开，文件交给它的默认程序。没打开成的发一条通知：桌面的搜索框已经收起来了，
    /// 错误还给它没人看得到。
    pub(crate) async fn open(&self, id: &str) -> zbus::fdo::Result<()> {
        let path = path_of(id)?;
        let token = self.token();
        let is_folder = tokio::fs::metadata(&path)
            .await
            .is_ok_and(|metadata| metadata.is_dir());
        let opened = match is_folder {
            true => self.show("ShowFolders", id, token).await,
            false => {
                let context = LaunchContext {
                    terminal: self.terminal.clone(),
                    activation_token: token,
                };
                self.open_file(&path, &context).await
            }
        };
        self.report(&path, opened).await
    }

    pub(crate) async fn show_in_folder(&self, id: &str) -> zbus::fdo::Result<()> {
        let path = path_of(id)?;
        let shown = self.show("ShowItems", id, self.token()).await;
        self.report(&path, shown).await
    }

    /// 在主程序里接着搜。
    pub(crate) async fn search(&self, terms: &str) -> zbus::fdo::Result<()> {
        let token = self.token().unwrap_or_default();
        self.connection
            .call_method(
                Some(FILE_MANAGER_ACTIVATION_BUS_NAME),
                FILE_MANAGER_ACTIVATION_OBJECT_PATH,
                Some("io.github.nsjsv.Bennu.Activation1"),
                "Search",
                &(terms, token),
            )
            .await?;
        Ok(())
    }

    async fn open_file(&self, path: &Path, context: &LaunchContext) -> Result<(), String> {
        let read = path.to_path_buf();
        let mime = tokio::task::spawn_blocking(move || MimeDatabase::system().type_of_file(&read))
            .await
            .expect("认类型不会崩");
        open_path(path, &mime, context)
            .await
            .map_err(|error| error.to_string())
    }

    /// 经 Bennu 自己的总线名叫：没开就由总线启动，开新窗口还是并进开着的照设置走。
    async fn show(&self, method: &str, id: &str, token: Option<String>) -> Result<(), String> {
        self.connection
            .call_method(
                Some(FILE_MANAGER_ACTIVATION_BUS_NAME),
                FILE_MANAGER1_OBJECT_PATH,
                Some("org.freedesktop.FileManager1"),
                method,
                &(vec![id], token.unwrap_or_default()),
            )
            .await
            .map(drop)
            .map_err(|error| error.to_string())
    }

    async fn report(&self, path: &Path, outcome: Result<(), String>) -> zbus::fdo::Result<()> {
        let Err(reason) = outcome else {
            return Ok(());
        };
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy();
        let summary = tr!("Could not open %1", name);
        publish_desktop_notification(&summary, &reason)
            .await
            .map_err(|error| zbus::fdo::Error::Failed(error.to_string()))
    }
}

/// 交给桌面认是哪一条的编号：地址，非 UTF-8 的名字也不丢。
pub(crate) fn id_of(path: PathBuf) -> String {
    file_uris(&[path]).remove(0)
}

/// 编号是总线上别的程序给回来的。
fn path_of(id: &str) -> zbus::fdo::Result<PathBuf> {
    match parse_file_uri_list(id).as_deref() {
        Ok([path]) => Ok(path.clone()),
        _ => Err(zbus::fdo::Error::InvalidArgs(format!(
            "not a result: {id:?}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    use super::*;

    #[test]
    fn a_result_is_opened_by_the_very_path_it_was_found_at() {
        for name in [b"/tmp/a b%20\n.txt".to_vec(), b"/tmp/\xFF".to_vec()] {
            let path = PathBuf::from(OsString::from_vec(name));
            assert_eq!(path_of(&id_of(path.clone())).unwrap(), path);
        }
        for odd in [
            "",
            "/tmp/a",
            "file:///a\nfile:///b",
            "https://example.test/a",
        ] {
            assert!(path_of(odd).is_err(), "{odd}");
        }
    }
}
