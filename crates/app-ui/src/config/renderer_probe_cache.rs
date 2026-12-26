//! config.toml 的 `renderer_probe_cache` 段，归启动探针所有。它是缓存：读不懂就当
//! 没有，下次探针重写；也因此不值得为它改动一份读不懂的文件——启动修复要看到
//! 原文才能备份。

use std::io;
use std::path::Path;

use super::config_file::{
    config_file_path, read_config_file, write_config_file, ConfigFileContent,
};

const RENDERER_PROBE_CACHE_KEY: &str = "renderer_probe_cache";

/// 渲染探针结果的落盘记录。字段保持原始字符串,语义校验由 startup_probe_cache
/// 完成;解析时任何字段类型不对就整段丢弃,由下次启动重新探针写回。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RendererProbeCacheRecord {
    pub(crate) version: i64,
    pub(crate) rendering_gpu_preference: String,
    /// 画桌面的那块卡；认不出来、或者选了高性能显卡时没有。
    pub(crate) display_gpu: Option<String>,
    pub(crate) backend: String,
    pub(crate) power: String,
}

pub(crate) fn load_renderer_probe_cache() -> Option<RendererProbeCacheRecord> {
    load_renderer_probe_cache_at(&config_file_path())
}

pub(crate) fn save_renderer_probe_cache(record: &RendererProbeCacheRecord) -> io::Result<()> {
    save_renderer_probe_cache_at(&config_file_path(), record)
}

pub(super) fn load_renderer_probe_cache_at(path: &Path) -> Option<RendererProbeCacheRecord> {
    match read_config_file(path).ok()? {
        ConfigFileContent::Parsed { document, .. } => parse_renderer_probe_cache(&document),
        ConfigFileContent::Missing | ConfigFileContent::Unparseable { .. } => None,
    }
}

pub(super) fn save_renderer_probe_cache_at(
    path: &Path,
    record: &RendererProbeCacheRecord,
) -> io::Result<()> {
    let mut document = writable_document(path)?;
    document.insert(
        RENDERER_PROBE_CACHE_KEY.to_owned(),
        toml::Value::Table(renderer_probe_cache_table(record)),
    );
    write_config_file(path, &document)
}

/// 现有文档（文件不存在就是空的）；文件读不懂时拒绝写入。
fn writable_document(path: &Path) -> io::Result<toml::Table> {
    match read_config_file(path)? {
        ConfigFileContent::Missing => Ok(toml::Table::new()),
        ConfigFileContent::Parsed { document, .. } => Ok(document),
        ConfigFileContent::Unparseable { .. } => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "config.toml cannot be parsed; leaving it untouched for startup to back up",
        )),
    }
}

fn parse_renderer_probe_cache(document: &toml::Table) -> Option<RendererProbeCacheRecord> {
    let section = document.get(RENDERER_PROBE_CACHE_KEY)?.as_table()?;
    let table_string = |key: &str| -> Option<String> {
        section
            .get(key)
            .and_then(toml::Value::as_str)
            .map(str::to_owned)
    };
    Some(RendererProbeCacheRecord {
        version: section.get("version")?.as_integer()?,
        rendering_gpu_preference: table_string("rendering_gpu_preference")?,
        display_gpu: table_string("display_gpu"),
        backend: table_string("backend")?,
        power: table_string("power")?,
    })
}

fn renderer_probe_cache_table(record: &RendererProbeCacheRecord) -> toml::Table {
    let text = |value: &str| toml::Value::String(value.to_owned());
    let mut section = toml::Table::from_iter([
        ("version".to_owned(), toml::Value::Integer(record.version)),
        (
            "rendering_gpu_preference".to_owned(),
            text(&record.rendering_gpu_preference),
        ),
        ("backend".to_owned(), text(&record.backend)),
        ("power".to_owned(), text(&record.power)),
    ]);
    if let Some(display_gpu) = &record.display_gpu {
        section.insert("display_gpu".to_owned(), text(display_gpu));
    }
    section
}
