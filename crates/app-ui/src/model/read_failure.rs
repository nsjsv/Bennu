use super::LocationKey;

/// 一个位置读不出来：文件区不列条目，改成说明和能做的事。按位置记，换了位置自然不显示；
/// 下一次读这个位置时清掉。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LocationReadFailure {
    pub(crate) location: LocationKey,
    pub(crate) reason: ReadFailureReason,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReadFailureReason {
    /// 当前用户没有权限进这个文件夹。
    PermissionDenied,
    /// 以管理员身份读时授权没给（拒了、关了授权框、没有能弹框的授权程序）。
    NotAuthorized,
    /// 以管理员身份读不了，带原因（系统没有 GVfs 的 admin 后端等）。
    AdministratorFailed(String),
    /// 别的原因读不了，带一句原因：压缩包坏了、网络断了。
    Unreadable(String),
}
