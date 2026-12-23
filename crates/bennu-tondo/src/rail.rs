//! 带侧栏的窗口（主窗口、设置、文件选择）里侧栏怎么放。嵌入的就是窗口底，贴着窗口左边从顶到底。悬浮的是浮在内容那张
//! 纸上的一块圆角面板，四周留空、比纸透，靠影子和底分开，不描边；它的圆角和窗口的圆角同心。

use bennu_theme::window_controls::SidebarStyle;
use tondo_ui::{container, fill, Corner, Element, Tone};

/// 悬浮的侧栏垫的影子：散到四周的空白边上正好淡完，不会在内容区的边上切出一条线。
const FLOATING_SHADOW: f32 = 4.0;

/// 侧栏四周各空多少（逻辑像素）。侧栏里顶上那条矮掉两倍这么多，和内容区顶栏的按钮就在一条线上。
pub const fn rail_margin(style: SidebarStyle) -> f32 {
    match style {
        SidebarStyle::Embedded => 0.0,
        SidebarStyle::Floating => 8.0,
    }
}

/// 把侧栏的内容照 `style` 放好，占满给它的那一栏。
pub fn rail<S: 'static>(style: SidebarStyle, content: Element<S>) -> Element<S> {
    let panel = container(content).width(fill()).height(fill());
    match style {
        SidebarStyle::Embedded => panel.into(),
        SidebarStyle::Floating => container(
            panel
                .background(Tone::Rail)
                .corner(Corner::Popover)
                .shadow(FLOATING_SHADOW),
        )
        .padding(rail_margin(style))
        .background(Tone::Sheet)
        .width(fill())
        .height(fill())
        .into(),
    }
}
