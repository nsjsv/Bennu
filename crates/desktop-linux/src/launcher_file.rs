//! 启动器文件（`.desktop`）里用户改得了的那几项：读出来，把改过的写回去。没改的键、注释、翻译、
//! 先后都照原样留着。

use std::path::{Path, PathBuf};

use gio::glib::{self, KeyFile, KeyFileError, KeyFileFlags};

use crate::command_line::{split_command_line, CommandLineError};
use crate::desktop_file::kconfig_unescape;

const DESKTOP_ENTRY: &str = "Desktop Entry";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LauncherKind {
    /// 启动一个程序：有命令、工作目录、在不在终端里跑。
    Application,
    /// 打开一个网址：只有网址。
    Link,
}

/// 用户看得到的那几项；另一种启动器才有的是空的。没写的和写了空的一样。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launcher {
    pub kind: LauncherKind,
    pub name: String,
    pub comment: String,
    /// 图标主题里的名字，或者图片的完整路径。
    pub icon: String,
    pub command: String,
    pub working_directory: String,
    pub in_terminal: bool,
    pub address: String,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LauncherFileError {
    #[error("{0}")]
    Malformed(String),
    /// 不是启动程序的，也不是网址；里面是文件写的 `Type`。
    #[error("unsupported launcher type \"{0}\"")]
    UnsupportedType(String),
}

/// 填的东西存下去就用不了了。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LauncherProblem {
    NameMissing,
    CommandMissing,
    CommandUnreadable(CommandLineError),
    AddressInvalid,
}

impl Launcher {
    /// `locale` 是界面语言（`zh_CN`）：名称、说明、图标读的是这种语言的那一份；不给就读不分语言的。
    pub fn read(text: &str, locale: Option<&str>) -> Result<Self, LauncherFileError> {
        let file = key_file(text)?;
        let kind = match file.string(DESKTOP_ENTRY, "Type") {
            Ok(kind) if kind == "Application" => LauncherKind::Application,
            Ok(kind) if kind == "Link" => LauncherKind::Link,
            Ok(other) => return Err(LauncherFileError::UnsupportedType(other.into())),
            Err(error) => return Err(malformed(&error)),
        };
        let plain = |key| written(file.string(DESKTOP_ENTRY, key));
        let localized = |key| match locale {
            Some(locale) => written(file.locale_string(DESKTOP_ENTRY, key, Some(locale))),
            None => plain(key),
        };
        let mut launcher = Self {
            kind,
            name: localized("Name")?,
            comment: localized("Comment")?,
            icon: localized("Icon")?,
            command: String::new(),
            working_directory: String::new(),
            in_terminal: false,
            address: String::new(),
        };
        match kind {
            LauncherKind::Application => {
                launcher.command = command(&file)?;
                launcher.working_directory = plain("Path")?;
                // 写得不对的（`True`、`yes`）启动时按不在终端里跑，这里也这么显示。
                launcher.in_terminal = file.boolean(DESKTOP_ENTRY, "Terminal").unwrap_or(false);
            }
            LauncherKind::Link => launcher.address = plain("URL")?,
        }
        Ok(launcher)
    }

    /// 从 `before` 改成这样，存得下去吗。原来就缺的、就写坏的不拦：没动过的不会写。
    pub fn problem_after(&self, before: &Self) -> Option<LauncherProblem> {
        if self.name.trim().is_empty() {
            return Some(LauncherProblem::NameMissing);
        }
        if self.command != before.command {
            if self.command.trim().is_empty() {
                return Some(LauncherProblem::CommandMissing);
            }
            if let Err(error) = split_command_line(&self.command) {
                return Some(LauncherProblem::CommandUnreadable(error));
            }
        }
        let address_broken =
            self.address != before.address && url::Url::parse(&self.address).is_err();
        address_broken.then_some(LauncherProblem::AddressInvalid)
    }

    /// 把 `text` 里从 `before` 改成了这样的那几项换掉。
    pub fn write_changes(
        &self,
        before: &Self,
        text: &str,
        locale: Option<&str>,
    ) -> Result<String, LauncherFileError> {
        let file = key_file(text)?;
        for (key, before, after) in [
            ("Name", &before.name, &self.name),
            ("Comment", &before.comment, &self.comment),
            ("Icon", &before.icon, &self.icon),
        ] {
            if before == after {
                continue;
            }
            // 显示的是哪种语言的就改哪一份；清空时那一份留个空的，删掉的话会露出别的语言的。
            let shown =
                locale.and_then(|locale| file.locale_for_key(DESKTOP_ENTRY, key, Some(locale)));
            match shown {
                Some(shown) => file.set_locale_string(DESKTOP_ENTRY, key, &shown, after),
                None => set_or_remove(&file, key, after)?,
            }
        }
        for (key, before, after) in [
            ("Exec", &before.command, &self.command),
            ("Path", &before.working_directory, &self.working_directory),
            ("URL", &before.address, &self.address),
        ] {
            if before != after {
                set_or_remove(&file, key, after)?;
            }
        }
        if before.in_terminal != self.in_terminal {
            file.set_boolean(DESKTOP_ENTRY, "Terminal", self.in_terminal);
        }
        Ok(file.to_data().into())
    }
}

/// 改 `path` 这个启动器时存到哪里。系统的程序列表里的（装软件带来的，升级会换掉，多半也写不了）存成
/// 自己那份同名的，程序列表里它盖住系统的；别处的就是它自己。
pub fn launcher_destination(path: &Path) -> PathBuf {
    destination_among(path, &glib::system_data_dirs(), &glib::user_data_dir())
}

fn destination_among(path: &Path, system_data: &[PathBuf], user_data: &Path) -> PathBuf {
    let own = user_data.join("applications");
    if path.starts_with(&own) {
        return path.to_path_buf();
    }
    let Some(listed) = system_data
        .iter()
        .find_map(|folder| path.strip_prefix(folder.join("applications")).ok())
    else {
        return path.to_path_buf();
    };
    // 子文件夹里的程序，标识是把 `/` 换成 `-`：放在自己那边最外层、叫这个名字才盖得住。
    let mut name = std::ffi::OsString::new();
    for part in listed {
        if !name.is_empty() {
            name.push("-");
        }
        name.push(part);
    }
    own.join(name)
}

fn key_file(text: &str) -> Result<KeyFile, LauncherFileError> {
    let file = KeyFile::new();
    file.load_from_data(
        text,
        KeyFileFlags::KEEP_COMMENTS | KeyFileFlags::KEEP_TRANSLATIONS,
    )
    .map_err(|error| malformed(&error))?;
    Ok(file)
}

fn malformed(error: &glib::Error) -> LauncherFileError {
    LauncherFileError::Malformed(error.message().to_owned())
}

fn written(value: Result<glib::GString, glib::Error>) -> Result<String, LauncherFileError> {
    match value {
        Ok(value) => Ok(value.into()),
        Err(error) if error.matches(KeyFileError::KeyNotFound) => Ok(String::new()),
        Err(error) => Err(malformed(&error)),
    }
}

/// 引号写成了 `\"`、规范不认的命令很常见（有的桌面照样能启动），也显示出来让人改。
fn command(file: &KeyFile) -> Result<String, LauncherFileError> {
    match file.string(DESKTOP_ENTRY, "Exec") {
        Err(error) if error.matches(KeyFileError::InvalidValue) => {
            let raw = file
                .value(DESKTOP_ENTRY, "Exec")
                .map_err(|error| malformed(&error))?;
            Ok(kconfig_unescape(&raw))
        }
        value => written(value),
    }
}

fn set_or_remove(file: &KeyFile, key: &str, value: &str) -> Result<(), LauncherFileError> {
    if !value.is_empty() {
        file.set_string(DESKTOP_ENTRY, key, value);
        return Ok(());
    }
    match file.remove_key(DESKTOP_ENTRY, key) {
        // 存之前重新读的，这期间别的程序可能已经删了它。
        Err(error) if !error.matches(KeyFileError::KeyNotFound) => Err(malformed(&error)),
        _ => Ok(()),
    }
}

#[cfg(test)]
#[path = "launcher_file_tests.rs"]
mod tests;
