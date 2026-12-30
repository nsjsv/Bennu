//! 向搜索服务问。范围是全部索引，和主程序搜索页默认的一样；索引关了就什么都没有，不当场扫磁盘。

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use file_core::mime::{MimeDatabase, NameType};
use file_search::{
    default_socket_path, search_index_enabled_in, search_via_socket_with_cancellation, MatchSource,
    SearchError, SearchFileKind, SearchFilters, SearchHit, SearchMatchMode, SearchOrder,
    SearchQuery, SearchResult, SearchRuntimeIdentity, SearchScope, SearchTextScope,
};
use tokio::process::Command;
use tokio::sync::OnceCell;
use tokio_util::sync::CancellationToken;

/// 桌面的搜索框里一家只摆得下几条，要看全部的到主程序里搜。
const MOST_RESULTS: usize = 12;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Found {
    pub(crate) path: PathBuf,
    pub(crate) name: String,
    pub(crate) icon: String,
    /// 名字对上的，还是只有里面的字对上。
    pub(crate) by_name: bool,
}

#[derive(Default)]
pub(crate) struct Index {
    /// 正在查的那一次。用户又打了一个字母，上一次的就没人要了。
    running: Mutex<CancellationToken>,
    service_started: OnceCell<()>,
}

impl Index {
    /// 又问了一次时，前一次交回空的。
    pub(crate) async fn find(&self, terms: &str) -> SearchResult<Vec<Found>> {
        let terms = terms.trim();
        let config = file_core::app_dirs::app_config_file();
        let cancellation = CancellationToken::new();
        std::mem::replace(
            &mut *self.running.lock().expect("拿着锁时不会崩"),
            cancellation.clone(),
        )
        .cancel();
        if !worth_searching(terms) || !search_index_enabled_in(&config) {
            return Ok(Vec::new());
        }
        match self.hits(terms, cancellation).await {
            Ok(hits) => {
                let types = MimeDatabase::system();
                Ok(hits.into_iter().map(|hit| found(hit, &types)).collect())
            }
            Err(SearchError::Cancelled) => Ok(Vec::new()),
            Err(error) => Err(error),
        }
    }

    async fn hits(
        &self,
        terms: &str,
        cancellation: CancellationToken,
    ) -> SearchResult<Vec<SearchHit>> {
        let socket = default_socket_path()?;
        let query = SearchQuery {
            query_id: 1,
            terms: terms.to_owned(),
            text_scope: SearchTextScope::NameAndContent,
            match_mode: SearchMatchMode::Plain,
            scope: SearchScope::Global,
            recursive: true,
            filters: SearchFilters::default(),
            order: SearchOrder::default(),
            limit: MOST_RESULTS,
            cursor: None,
        };
        let ask =
            || search_via_socket_with_cancellation(&socket, query.clone(), cancellation.clone());
        match ask().await {
            // 登录以后还没开过主程序，搜索服务没起来。
            Err(SearchError::ProtocolIo(_)) if !self.service_started.initialized() => {
                self.service_started.get_or_try_init(start_service).await?;
                ask().await
            }
            outcome => outcome,
        }
        .map(|batch| batch.hits)
    }
}

/// 一两个拉丁字母什么都对得上，问了也没用；一个汉字已经是一个词。
fn worth_searching(terms: &str) -> bool {
    !terms.is_ascii() || terms.len() > 2
}

/// 经 systemd 起，内存上限和自己关掉的开关都在它的 unit 里管着；服务能答了才返回。
async fn start_service() -> SearchResult<()> {
    let unit = SearchRuntimeIdentity::from_environment()?.systemd_unit();
    let status = Command::new("systemctl")
        .args(["--user", "start", unit])
        .status()
        .await?;
    match status.success() {
        true => Ok(()),
        false => Err(SearchError::ProtocolIo(std::io::Error::other(format!(
            "systemctl could not start {unit}: {status}"
        )))),
    }
}

fn found(hit: SearchHit, types: &MimeDatabase) -> Found {
    let icon = match hit.kind {
        SearchFileKind::Directory => "folder".to_owned(),
        _ => file_icon(&hit.path, types),
    };
    Found {
        name: hit.display_name,
        icon,
        by_name: hit.match_source != MatchSource::Content,
        path: hit.path,
    }
}

/// 只看名字：读内容要碰一次每个文件的盘。
fn file_icon(path: &Path, types: &MimeDatabase) -> String {
    let mime = path
        .file_name()
        .map_or(NameType::Unknown, |name| types.type_from_name(name))
        .without_content()
        .unwrap_or_else(|| "text/plain".to_owned());
    match types.generic_icon(&mime) {
        Some(icon) => icon.to_owned(),
        // 库里没单写的，规范定的是「大类-x-generic」。
        None => format!("{}-x-generic", mime.split('/').next().unwrap_or("text")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_letter_or_two_is_not_searched_but_one_chinese_character_is() {
        for (terms, searched) in [
            ("", false),
            ("a", false),
            ("ab", false),
            ("abc", true),
            ("猫", true),
        ] {
            assert_eq!(worth_searching(terms), searched, "{terms}");
        }
    }
}
