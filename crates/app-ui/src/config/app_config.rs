//! config.toml 里归用户设置的两个键。文件的读写规则见 `config_file`，探针缓存段见
//! `renderer_probe_cache`。

use std::io;
use std::path::Path;

use bennu_localization::io_error_text;
use bennu_state::PreferencesChange;

use super::config_file::{
    back_up_config_file, config_file_path, read_config_file, write_config_file, ConfigFileContent,
};
use super::settings_recovery::{ResetSettings, SettingsRecovery, SettingsSource};
use super::{default_user_config, RenderingGpuPreference, UserConfig};

const RENDERING_BACKEND_KEY: &str = "rendering_backend";
/// 服务启动前也读这一项（`file_search::search_index_enabled_in`），键名只在那边定义。
const SEARCH_INDEX_ENABLED_KEY: &str = file_search::SEARCH_INDEX_ENABLED_KEY;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AppConfig {
    pub(crate) rendering_gpu_preference: RenderingGpuPreference,
    pub(crate) search_index_enabled: bool,
}

impl AppConfig {
    pub(crate) fn from_user_config(config: &UserConfig) -> Self {
        Self {
            rendering_gpu_preference: config.rendering_gpu_preference,
            search_index_enabled: config.search_index_enabled,
        }
    }

    pub(crate) fn apply_to_user_config(&self, config: &mut UserConfig) {
        config.rendering_gpu_preference = self.rendering_gpu_preference;
        config.search_index_enabled = self.search_index_enabled;
    }
}

pub(crate) fn default_app_config() -> AppConfig {
    AppConfig::from_user_config(&default_user_config())
}

/// 界面起来之前的读取方（渲染探针）用：只读，读不了、读不懂的项用
/// 默认值。备份与提示归启动加载（`load_and_repair_app_config`）。
pub(crate) fn load_app_config() -> AppConfig {
    load_app_config_at(&config_file_path())
}

pub(super) fn load_app_config_at(path: &Path) -> AppConfig {
    match read_config_file(path) {
        Ok(ConfigFileContent::Parsed { document, .. }) => {
            app_config_from_document(&document).config
        }
        Ok(ConfigFileContent::Missing | ConfigFileContent::Unparseable { .. }) | Err(_) => {
            default_app_config()
        }
    }
}

/// 启动时读到的应用配置，以及读的过程中要告诉用户的事。
#[derive(Debug)]
pub(crate) struct LoadedAppConfig {
    pub(crate) config: AppConfig,
    pub(crate) recovery: Option<SettingsRecovery>,
}

/// 启动加载，规则与设置相同：读不懂的项恢复默认，原文件先备份再写回修复后的键；
/// 读不了时用默认值、本次不写回。
pub(crate) fn load_and_repair_app_config() -> LoadedAppConfig {
    load_and_repair_app_config_at(&config_file_path())
}

pub(super) fn load_and_repair_app_config_at(path: &Path) -> LoadedAppConfig {
    match read_config_file(path) {
        Err(error) => LoadedAppConfig {
            config: default_app_config(),
            recovery: Some(SettingsRecovery::Unavailable {
                source: SettingsSource::AppConfig,
                error: io_error_text(&error),
            }),
        },
        Ok(ConfigFileContent::Missing) => LoadedAppConfig {
            config: default_app_config(),
            recovery: None,
        },
        Ok(ConfigFileContent::Unparseable { content }) => repair_app_config(
            path,
            &content,
            toml::Table::new(),
            default_app_config(),
            ResetSettings::All,
        ),
        Ok(ConfigFileContent::Parsed { text, document }) => {
            let interpreted = app_config_from_document(&document);
            if interpreted.unreadable.is_empty() {
                return LoadedAppConfig {
                    config: interpreted.config,
                    recovery: None,
                };
            }
            let reset = ResetSettings::Keys(
                interpreted
                    .unreadable
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
            );
            repair_app_config(path, text.as_bytes(), document, interpreted.config, reset)
        }
    }
}

/// 备份失败时原文件不动，本次也不再写回配置。备份成功而写回失败只记日志：原文件
/// 已有备份，之后照常保存会再写。
fn repair_app_config(
    path: &Path,
    original: &[u8],
    mut document: toml::Table,
    config: AppConfig,
    reset: ResetSettings,
) -> LoadedAppConfig {
    let recovery = match back_up_config_file(path, original) {
        Ok(backup) => {
            insert_app_config_keys(&mut document, &config);
            if let Err(error) = write_config_file(path, &document) {
                tracing::warn!(%error, backup = %backup.display(), "repaired config.toml was not written back");
            }
            SettingsRecovery::Restored {
                source: SettingsSource::AppConfig,
                reset,
                backup,
            }
        }
        Err(error) => SettingsRecovery::NotBackedUp {
            source: SettingsSource::AppConfig,
            error: io_error_text(&error),
        },
    };
    LoadedAppConfig {
        config,
        recovery: Some(recovery),
    }
}

/// 只写这三个键，文件里其余的键（探针缓存段、本版本不认识的键）原样保留；现有
/// 文件读不懂时先备份再写。
/// 只写这个进程改过的键（`change.seen` 是它上次读到或写下的）：别的 Bennu 进程刚改的
/// 键保留文件里现在的值。
pub(crate) fn save_app_config(change: &PreferencesChange<AppConfig>) -> io::Result<()> {
    save_app_config_at(&config_file_path(), change)
}

pub(super) fn save_app_config_at(
    path: &Path,
    change: &PreferencesChange<AppConfig>,
) -> io::Result<()> {
    let mut document = match read_config_file(path)? {
        ConfigFileContent::Missing => toml::Table::new(),
        ConfigFileContent::Parsed { document, .. } => document,
        ConfigFileContent::Unparseable { content } => {
            back_up_config_file(path, &content)?;
            toml::Table::new()
        }
    };
    insert_changed_app_config_keys(&mut document, change);
    write_config_file(path, &document)
}

/// `app_config_from_document` 的结果：配置，以及存在但读不懂、已用默认值的键。
struct InterpretedAppConfig {
    config: AppConfig,
    unreadable: Vec<&'static str>,
}

fn app_config_from_document(document: &toml::Table) -> InterpretedAppConfig {
    let mut config = default_app_config();
    let mut unreadable = Vec::new();
    if let Some(preference) = read_key(document, RENDERING_BACKEND_KEY, &mut unreadable, |value| {
        value
            .as_str()
            .and_then(RenderingGpuPreference::from_config_value)
    }) {
        config.rendering_gpu_preference = preference;
    }
    if let Some(enabled) = read_key(
        document,
        SEARCH_INDEX_ENABLED_KEY,
        &mut unreadable,
        toml::Value::as_bool,
    ) {
        config.search_index_enabled = enabled;
    }
    InterpretedAppConfig { config, unreadable }
}

/// 键不存在为 None（用默认值，旧版本没有这一项不算读不懂）；存在但 `read` 解释不了
/// 时记入 `unreadable`。
fn read_key<'a, T>(
    document: &'a toml::Table,
    key: &'static str,
    unreadable: &mut Vec<&'static str>,
    read: impl FnOnce(&'a toml::Value) -> Option<T>,
) -> Option<T> {
    let value = read(document.get(key)?);
    if value.is_none() {
        unreadable.push(key);
    }
    value
}

/// 改过的键写进去；文件里还没有的键也补上。
fn insert_changed_app_config_keys(
    document: &mut toml::Table,
    change: &PreferencesChange<AppConfig>,
) {
    let mut seen = toml::Table::new();
    insert_app_config_keys(&mut seen, &change.seen);
    let mut current = toml::Table::new();
    insert_app_config_keys(&mut current, &change.current);
    for (key, value) in current {
        if seen.get(&key) != Some(&value) || !document.contains_key(&key) {
            document.insert(key, value);
        }
    }
}

fn insert_app_config_keys(document: &mut toml::Table, config: &AppConfig) {
    document.insert(
        RENDERING_BACKEND_KEY.to_owned(),
        toml::Value::String(config.rendering_gpu_preference.config_value().to_owned()),
    );
    document.insert(
        SEARCH_INDEX_ENABLED_KEY.to_owned(),
        toml::Value::Boolean(config.search_index_enabled),
    );
}
