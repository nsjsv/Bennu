//! 选择窗口一开多大、最小多大。

use bennu_ui_types::Size;

/// 每请求窗口的初始尺寸。
pub(crate) fn window_size() -> Size {
    // 列表四列按主程序默认列宽放得下（侧栏 180 + 名称 320 + 修改时间 168 + 大小、类型各 96）。
    Size::new(960.0, 640.0)
}

pub(crate) fn window_min_size() -> Size {
    Size::new(640.0, 420.0)
}
