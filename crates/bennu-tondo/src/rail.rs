//! 带侧栏的窗口（主窗口、设置、文件选择）里侧栏和内容怎么放。嵌入的侧栏就是窗口底，贴着窗口左边从顶到底，内容那张纸在
//! 它右边。悬浮的侧栏是浮在纸上的一块圆角玻璃，四周露出纸：横着滚的内容从它底下滑过去，糊开了透出来。换样子时一路浮
//! 起来、收回边上。

use bennu_theme::window_controls::SidebarStyle;
use tondo_ui::{container, fill, split, Axis, Corner, Element, Split, Tone};

/// 悬浮的侧栏的圆角。
pub const RAIL_CORNER: Corner = Corner::Popover;

/// 侧栏四周各空多少（逻辑像素）。
pub const fn rail_margin(style: SidebarStyle) -> f32 {
    match style {
        SidebarStyle::Embedded => 0.0,
        SidebarStyle::Floating => 8.0,
    }
}

/// 左边的侧栏 `rail` 和右边的内容 `sheet` 照 `style` 放好，占满窗口。`.at(…)` 这些说的都是侧栏本身多宽。侧栏的上沿和
/// 内容的齐，不管哪种样子：顶上那条和工具栏一样高，按钮就在一条线上。收着侧栏时给 `None`。
pub fn beside_rail<S: 'static>(
    style: SidebarStyle,
    rail: impl Into<Option<Element<S>>>,
    sheet: Element<S>,
) -> Split<S> {
    let sheet: Element<S> = container(sheet)
        .background(Tone::Sheet)
        .width(fill())
        .height(fill())
        .into();
    // 不加影子：四周只空这么窄一圈，影子会把它整圈压黑。底色的明暗够把玻璃和纸分开。
    split(Axis::Horizontal, rail, sheet).floating(rail_margin(style), RAIL_CORNER)
}
