//! 换文件时不闪「加载中」：加载得快就一直空着，内容到了从底色淡入；半秒还没好才淡入「加载中」。

use std::time::Duration;

/// 加载多久还没好才显出「加载中」：短于它的加载一律空着等，换文件就不闪字了。等尺寸才开的
/// 独立窗口到这时也先开出来（`preview_window_deadline_command`）。
pub(crate) const LOADING_HINT_DELAY: Duration = Duration::from_millis(500);
