//! 目录扫描与内容加载载荷：扫描结果按目标路径回填根列表或展开节点。
//! 独立成文件，控制 picker_session/mod.rs 的行数。

use file_operations::file_error_text;
use std::collections::HashMap;
use std::path::PathBuf;

use crate::picker_session::PickerLocation;
use file_core::entry::DirectoryEntry;
use file_core::scan::{scan_directory_with_progress, ScanOptions};
use tokio_util::sync::CancellationToken;

use super::search::{search_entries, SearchMatch};
use file_core::trash_bin::scan_trash;

/// 目录内容加载状态（根列表与展开节点共用）。
pub(crate) enum DirectoryListing {
    Pending,
    Ready(Vec<DirectoryEntry>),
    Failed(String),
}

/// 扫描完成载荷：携带扫描目标，供会话把结果路由回根列表或展开节点。
#[derive(Debug, Clone)]
pub(crate) struct DirectoryScanResult {
    pub(crate) location: PickerLocation,
    pub(crate) outcome: Result<DirectoryScanOutcome, String>,
}

/// 扫描成功内容（避免 session 依赖 file-core 错误类型细节）。
#[derive(Debug, Clone, Default)]
pub(crate) struct DirectoryScanOutcome {
    pub(crate) entries: Vec<DirectoryEntry>,
    /// 搜索结果每一条要标出来的字；目录、回收站是空的。
    pub(crate) search_matches: HashMap<PathBuf, SearchMatch>,
}

/// 读一个位置的内容（上层在 Task 里调用）：目录走常规扫描，回收站走
/// 回收站列表。
/// 换了位置（`cancellation` 被取消）时停下：慢的网络盘、大范围搜索不白跑。
pub(crate) async fn scan_location(
    location: PickerLocation,
    cancellation: CancellationToken,
) -> Result<DirectoryScanOutcome, String> {
    match location {
        PickerLocation::Directory(directory) => scan_listing(directory, cancellation).await,
        PickerLocation::Trash => scan_trash_listing().await,
        PickerLocation::Search(spec) => search_entries(spec, cancellation).await,
    }
}

/// 隐藏文件也读进来：显不显示是会话里的开关（Ctrl+H），切换不用重扫。
fn listing_scan_options() -> ScanOptions {
    ScanOptions {
        include_hidden: true,
        ..ScanOptions::default()
    }
}

async fn scan_listing(
    directory: PathBuf,
    cancellation: CancellationToken,
) -> Result<DirectoryScanOutcome, String> {
    let scan =
        scan_directory_with_progress(&directory, listing_scan_options(), cancellation, |_| {})
            .await
            .map_err(|error| file_error_text(&error))?;
    Ok(DirectoryScanOutcome {
        entries: scan.entries,
        ..DirectoryScanOutcome::default()
    })
}

/// 回收站的列表来源。扫描给的条目名称已是原始文件名（丢弃冲突后缀），路径是
/// files/ 下的真实载荷路径——OpenFile 确认时返回的就是这个实际路径。
async fn scan_trash_listing() -> Result<DirectoryScanOutcome, String> {
    let scan = scan_trash(listing_scan_options())
        .await
        .map_err(|error| file_error_text(&error))?;
    let entries = scan.entries.into_iter().map(|trash| trash.entry).collect();
    Ok(DirectoryScanOutcome {
        entries,
        ..DirectoryScanOutcome::default()
    })
}
