//! 盖在画面左上角的信息层（视频、图片共用）：深色半透明底、浅色字，不管主题深浅、
//! 画面明暗都看得清；行多（几十条字幕轨）时在框里滚动。



/// 信息层、属性窗口「详细信息」的一行：名称和内容。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InfoRow {
    pub label: String,
    pub value: String,
}

