//! 索引总开关：设置里关掉索引，存在主程序配置文件（`config.toml`）的 `search_index_enabled`。主程序
//! 按它拉不拉服务；服务的 unit 启动前（`ExecCondition`，`bennu-searchd --check-enabled`）也按它，关着
//! 就不起——开机自启、手动 start 都一样，不会背着关掉的开关把主目录整个重新索引一遍（2026-12-07
//! B-018；KDE 的 Baloo 也这样：关了索引，索引进程启动时看到配置就退出）。

use std::path::Path;

pub const SEARCH_INDEX_ENABLED_KEY: &str = "search_index_enabled";
/// 没写这一项（新装、旧版本写的配置）时是开着的。
pub const SEARCH_INDEX_ENABLED_BY_DEFAULT: bool = true;

/// 服务启动前读：文件不在、读不了、读不懂、没有这一项都按默认（开着），和主程序读配置一样。
pub fn search_index_enabled_in(config_file: &Path) -> bool {
    std::fs::read_to_string(config_file)
        .ok()
        .and_then(|text| text.parse::<toml::Table>().ok())
        .and_then(|document| document.get(SEARCH_INDEX_ENABLED_KEY)?.as_bool())
        .unwrap_or(SEARCH_INDEX_ENABLED_BY_DEFAULT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_service_starts_unless_the_index_was_turned_off() {
        let directory = tempfile::tempdir().unwrap();
        let config = directory.path().join("config.toml");
        assert!(search_index_enabled_in(&config), "no config yet");

        let mut cases = vec![
            ("search_index_enabled = false\n", false),
            ("search_index_enabled = true\n", true),
            ("rendering_backend = \"auto\"\n", true),
            ("search_index_enabled = \"no\"\n", true),
            ("not toml at all [[[", true),
        ];
        for (text, enabled) in cases.drain(..) {
            std::fs::write(&config, text).unwrap();
            assert_eq!(search_index_enabled_in(&config), enabled, "{text}");
        }
    }
}
