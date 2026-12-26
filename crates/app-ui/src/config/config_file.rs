//! config.toml 这一个文件的读写规则：两个写入方——用户设置
//! （`app_config`）与渲染探针缓存（`renderer_probe_cache`）——各写各的键，文件里
//! 其余的键原样保留；语法坏的文件不经备份不会被覆盖。

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use file_core::whole_file::replace_whole_file;

pub(super) enum ConfigFileContent {
    Missing,
    Parsed {
        /// 原文：有读不懂的项要修复时据此备份。
        text: String,
        document: toml::Table,
    },
    /// 语法坏了，或者不是 UTF-8（用别的编码存过）：按原样备份。
    Unparseable {
        content: Vec<u8>,
    },
}

pub(super) fn config_file_path() -> PathBuf {
    file_core::app_dirs::app_config_file()
}

pub(super) fn read_config_file(path: &Path) -> io::Result<ConfigFileContent> {
    let content = match fs::read(path) {
        Ok(content) => content,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(ConfigFileContent::Missing)
        }
        Err(error) => return Err(error),
    };
    let text = match String::from_utf8(content) {
        Ok(text) => text,
        Err(error) => {
            return Ok(ConfigFileContent::Unparseable {
                content: error.into_bytes(),
            })
        }
    };
    Ok(match text.parse::<toml::Table>() {
        Ok(document) => ConfigFileContent::Parsed { text, document },
        Err(_) => ConfigFileContent::Unparseable {
            content: text.into_bytes(),
        },
    })
}

pub(super) fn write_config_file(path: &Path, document: &toml::Table) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let content = toml::to_string_pretty(document).map_err(io::Error::other)?;
    replace_whole_file(
        path,
        &format!("# Bennu application configuration\n{content}"),
    )
}

/// 原文另存为同目录的 `config.toml.<Unix 毫秒>.bak`（`create_new`，不覆盖已有备份），
/// 写完落盘。
pub(super) fn back_up_config_file(path: &Path, content: &[u8]) -> io::Result<PathBuf> {
    let since_epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?;
    let mut backup = path.as_os_str().to_owned();
    backup.push(format!(".{}.bak", since_epoch.as_millis()));
    let backup = PathBuf::from(backup);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&backup)?;
    file.write_all(content)?;
    file.sync_all()?;
    Ok(backup)
}
