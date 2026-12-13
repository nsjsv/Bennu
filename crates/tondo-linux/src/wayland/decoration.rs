//! 程序自己画的窗口外框（阴影、边框、圆角）：什么时候画、留多宽，指针落在外框上时拖哪条边。
//! 最大化、全屏、被平铺时合成器会在状态里说，这时不画，内容贴满。

use smithay_client_toolkit::seat::pointer::CursorIcon;
use smithay_client_toolkit::shell::xdg::window::WindowConfigure;
use tondo::{Color, Frame, FrameGeometry, FrameStyle, Size};
use wayland_protocols::xdg::shell::client::xdg_toplevel::ResizeEdge;

/// 内容外面留多宽画阴影（逻辑像素）。
const MARGIN: u32 = 28;
const SHADOW_SIGMA: f64 = 10.0;
/// 阴影往下偏（光从上面来）。
const SHADOW_OFFSET: f64 = 3.0;
const BORDER: f64 = 1.0;
/// 内容外面这么宽的一圈能拖着改大小；再外面的阴影点了穿过去，给下面的窗口。
pub(crate) const RESIZE_REACH: u32 = 10;
/// 离角这么近算拖角（两个方向一起改）。
const CORNER_REACH: f64 = 20.0;
/// 窗口没聚焦时阴影淡一些，一眼看得出哪个是当前窗口。
const INACTIVE_SHADOW: f32 = 0.55;
/// 圆角从离角多少倍半径处开始弯（和框架的平滑圆角一致），不透明区域、模糊区域要让开这一块。
const CORNER_EXTENT: f32 = 1.6;

/// 指针落在表面上哪里。
pub(crate) enum Zone {
    /// 内容里，坐标是内容的物理像素。
    Content {
        x: f64,
        y: f64,
    },
    Edge(ResizeEdge),
}

pub(crate) struct Decoration {
    shown: bool,
    activated: bool,
    frame: Option<Frame>,
    built_for: Option<(Size, FrameGeometry)>,
}

impl Decoration {
    pub(crate) fn new() -> Self {
        Self {
            shown: true,
            activated: true,
            frame: None,
            built_for: None,
        }
    }

    pub(crate) fn configure(&mut self, configure: &WindowConfigure) {
        let tiled = configure.is_tiled_left()
            || configure.is_tiled_right()
            || configure.is_tiled_top()
            || configure.is_tiled_bottom();
        self.shown = !(configure.is_maximized() || configure.is_fullscreen() || tiled);
        self.activated = configure.is_activated();
    }

    /// 内容外面留多宽（逻辑像素）；不画外框时是 0。
    pub(crate) fn margin(&self) -> u32 {
        if self.shown {
            MARGIN
        } else {
            0
        }
    }

    /// 圆角让开的那一块有多大（逻辑像素）；不画外框时内容是直角，是 0。
    pub(crate) fn corner(&self, style: &FrameStyle) -> u32 {
        if self.shown {
            (style.radius * CORNER_EXTENT).ceil() as u32
        } else {
            0
        }
    }

    /// 按内容尺寸和外框尺寸建好外框；和上次一样就不动。返回建没建新的（建了要整面重画）。
    pub(crate) fn rebuild(
        &mut self,
        content: Size,
        margin: i32,
        factor: f64,
        style: &FrameStyle,
    ) -> bool {
        if !self.shown {
            let had = self.frame.take().is_some();
            self.built_for = None;
            return had;
        }
        let geometry = FrameGeometry {
            margin,
            radius: (f64::from(style.radius) * factor) as f32,
            sigma: (SHADOW_SIGMA * factor) as f32,
            offset: (SHADOW_OFFSET * factor).round() as i32,
            border: (BORDER * factor) as f32,
        };
        if self.built_for == Some((content, geometry)) {
            return false;
        }
        self.frame = Some(Frame::new(content, geometry));
        self.built_for = Some((content, geometry));
        true
    }

    pub(crate) fn frame(&self) -> Option<&Frame> {
        self.frame.as_ref()
    }

    /// 边框和阴影的颜色：没聚焦时阴影淡一些。
    pub(crate) fn colors(&self, style: &FrameStyle) -> (Color, Color) {
        let shadow = if self.activated {
            style.shadow
        } else {
            style.shadow.with_alpha(style.shadow.a * INACTIVE_SHADOW)
        };
        (style.border, shadow)
    }

    /// 指针（表面上的逻辑坐标）落在哪。`content` 是内容的逻辑尺寸，`margin` 是外框的物理宽度。
    pub(crate) fn zone(
        &self,
        (x, y): (f64, f64),
        content: (u32, u32),
        factor: f64,
        margin: i32,
    ) -> Zone {
        let edge = f64::from(self.margin());
        let (width, height) = (f64::from(content.0), f64::from(content.1));
        let left = x < edge;
        let right = x >= edge + width;
        let top = y < edge;
        let bottom = y >= edge + height;
        if !(left || right || top || bottom) {
            let margin = f64::from(margin);
            return Zone::Content {
                x: x * factor - margin,
                y: y * factor - margin,
            };
        }
        let near_left = x < edge + CORNER_REACH;
        let near_right = x >= edge + width - CORNER_REACH;
        let near_top = y < edge + CORNER_REACH;
        let near_bottom = y >= edge + height - CORNER_REACH;
        Zone::Edge(if near_top && near_left && (top || left) {
            ResizeEdge::TopLeft
        } else if near_top && near_right && (top || right) {
            ResizeEdge::TopRight
        } else if near_bottom && near_left && (bottom || left) {
            ResizeEdge::BottomLeft
        } else if near_bottom && near_right && (bottom || right) {
            ResizeEdge::BottomRight
        } else if top {
            ResizeEdge::Top
        } else if bottom {
            ResizeEdge::Bottom
        } else if left {
            ResizeEdge::Left
        } else {
            ResizeEdge::Right
        })
    }
}

pub(crate) fn resize_cursor(edge: ResizeEdge) -> CursorIcon {
    match edge {
        ResizeEdge::Top => CursorIcon::NResize,
        ResizeEdge::Bottom => CursorIcon::SResize,
        ResizeEdge::Left => CursorIcon::WResize,
        ResizeEdge::Right => CursorIcon::EResize,
        ResizeEdge::TopLeft => CursorIcon::NwResize,
        ResizeEdge::TopRight => CursorIcon::NeResize,
        ResizeEdge::BottomLeft => CursorIcon::SwResize,
        ResizeEdge::BottomRight => CursorIcon::SeResize,
        _ => CursorIcon::Default,
    }
}
