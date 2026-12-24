//! 信息层（视频、图片共用）、属性窗口「详细信息」里的一行。

/// 信息层、属性窗口「详细信息」的一行：名称和内容。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InfoRow {
    pub label: String,
    pub value: String,
}
