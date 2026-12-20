//! 搜索结果在列表、网格里共用的文字：所在文件夹怎么写、摘要里搜到的字怎么加粗、网格的
//! 悬停提示。

use std::path::Path;



/// 所在文件夹，家目录缩成 `~`。
pub(crate) fn location_text(path: &Path, home: &Path) -> String {
    let Some(parent) = path.parent() else {
        return String::new();
    };
    home_relative_text(parent, home)
}

/// 家目录里的路径写成 `~/…`。
pub(crate) fn home_relative_text(path: &Path, home: &Path) -> String {
    // 家目录拿不到时退成 `/`，那时每条路径都会被缩成 `~`，不缩。
    match path.strip_prefix(home) {
        Ok(inside_home) if home != Path::new("/") => {
            if inside_home.as_os_str().is_empty() {
                "~".to_owned()
            } else {
                format!("~/{}", inside_home.to_string_lossy())
            }
        }
        _ => path.to_string_lossy().into_owned(),
    }
}

#[cfg(test)]
#[path = "search_result_text_tests.rs"]
mod tests;
