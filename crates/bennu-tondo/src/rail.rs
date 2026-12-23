//! 带侧栏的窗口（主窗口、设置、文件选择）里侧栏和内容怎么放。嵌入的侧栏就是窗口底，贴着窗口左边从顶到底，内容那张纸在
//! 它右边。悬浮的侧栏是浮在纸上的一块圆角玻璃，四周露出纸：横着滚的内容从它底下滑过去，糊开了透出来。

use bennu_theme::window_controls::SidebarStyle;
use tondo_ui::{container, fill, split, Axis, Corner, Element, Split, Tone};

/// 侧栏四周各空多少（逻辑像素）。侧栏里顶上那条矮掉两倍这么多，和内容区顶栏的按钮就在一条线上。
pub const fn rail_margin(style: SidebarStyle) -> f32 {
    match style {
        SidebarStyle::Embedded => 0.0,
        SidebarStyle::Floating => 8.0,
    }
}

/// 侧栏的圆角：嵌入的贴着窗口的边。
pub const fn rail_corner(style: SidebarStyle) -> Corner {
    match style {
        SidebarStyle::Embedded => Corner::Square,
        SidebarStyle::Floating => Corner::Popover,
    }
}

/// 左边的侧栏 `rail` 和右边的内容 `sheet` 照 `style` 放好，占满窗口。内容从左边 `.at(…)` 那么远开始：侧栏宽加上两边空的。
pub fn beside_rail<S: 'static>(
    style: SidebarStyle,
    rail: Element<S>,
    sheet: Element<S>,
) -> Split<S> {
    let rail = container(rail).width(fill()).height(fill());
    let sheet = container(sheet)
        .background(Tone::Sheet)
        .width(fill())
        .height(fill());
    match style {
        SidebarStyle::Embedded => split(Axis::Horizontal, rail, sheet),
        // 不加影子：四周只空这么窄一圈，影子会把它整圈压黑。底色的明暗够把玻璃和纸分开。
        SidebarStyle::Floating => {
            let panel = rail.background(Tone::Rail).corner(rail_corner(style));
            split(Axis::Horizontal, panel, sheet).floating(rail_margin(style))
        }
    }
}
