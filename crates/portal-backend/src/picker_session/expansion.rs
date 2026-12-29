//! 目录原地展开、多栏开着的栏：每个目录读到的内容。

use tokio_util::sync::{CancellationToken, DropGuard};

use super::DirectoryListing;

/// 一个展开着的目录的内容；收起就拿掉。
pub(crate) struct ExpansionState {
    pub(crate) listing: DirectoryListing,
    /// 拿掉时还没读完的不读了：按着方向键走过一串文件夹，只有停下的那个要读完。
    _reading: DropGuard,
}

impl ExpansionState {
    /// 刚展开、还没读到的，和读它时要看的令牌。
    pub(super) fn reading() -> (Self, CancellationToken) {
        let cancellation = CancellationToken::new();
        let state = Self {
            listing: DirectoryListing::Pending,
            _reading: cancellation.clone().drop_guard(),
        };
        (state, cancellation)
    }
}
