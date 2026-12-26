//! 程序自己画的窗口外框（阴影、边框、圆角）：什么时候画、留多宽，指针落在外框上时拖哪条边，交画面时怎么
//! 把内容放进外框里（两种显示协议共用）。最大化、全屏、被平铺时不画，内容贴满。
//!
//! 画不了阴影时（X11 上没有混合器）不留外圈，只在内容最外一圈描边（不然同色的两个窗口叠着分不出边），窗口边上往里
//! 一小条拖着改大小。

use tondo::{Canvas, Color, Frame, FrameGeometry, FrameStyle, PointerShape, Rect, Size};

/// 内容外面留多宽画阴影（逻辑像素）。
const MARGIN: u32 = 28;
const SHADOW_SIGMA: f64 = 10.0;
/// 阴影往下偏（光从上面来）。
const SHADOW_OFFSET: f64 = 3.0;
const BORDER: f64 = 1.0;
/// 内容外面这么宽的一圈能拖着改大小；再外面的阴影点了穿过去，给下面的窗口。
pub(crate) const RESIZE_REACH: u32 = 10;
/// 没有阴影那一圈时，内容边上往里这么宽拖着改大小：太宽会挡住贴边的控件（滚动条）。
const INSET_REACH: f64 = 4.0;
/// 离角这么近算拖角（两个方向一起改）。
const CORNER_REACH: f64 = 20.0;
/// 窗口没聚焦时阴影淡一些，一眼看得出哪个是当前窗口。
const INACTIVE_SHADOW: f32 = 0.55;
/// 圆角从离角多少倍半径处开始弯（和框架的平滑圆角一致），不透明区域、模糊区域要让开这一块。
const CORNER_EXTENT: f32 = 1.6;

/// 拖哪条边、哪个角改大小。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Edge {
    Top,
    Bottom,
    Left,
    Right,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Edge {
    pub(crate) fn pointer_shape(self) -> PointerShape {
        match self {
            Edge::Top => PointerShape::ResizeNorth,
            Edge::Bottom => PointerShape::ResizeSouth,
            Edge::Left => PointerShape::ResizeWest,
            Edge::Right => PointerShape::ResizeEast,
            Edge::TopLeft => PointerShape::ResizeNorthWest,
            Edge::TopRight => PointerShape::ResizeNorthEast,
            Edge::BottomLeft => PointerShape::ResizeSouthWest,
            Edge::BottomRight => PointerShape::ResizeSouthEast,
        }
    }
}

/// 指针落在窗口上哪里。
pub(crate) enum Zone {
    /// 内容里，坐标是内容的物理像素。
    Content {
        x: f64,
        y: f64,
    },
    Edge(Edge),
}

/// 外框画成什么样。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Look {
    /// 透明的一圈里画阴影（有混合器）。
    Shadowed,
    /// 不留外圈、不画阴影和圆角，只描边（X11 上没有混合器：透明的地方会是黑的）。
    Inset,
}

pub(crate) struct Decoration {
    look: Look,
    shown: bool,
    activated: bool,
    frame: Option<Frame>,
    built_for: Option<(Size, FrameGeometry)>,
}

impl Decoration {
    pub(crate) fn new(look: Look) -> Self {
        Self {
            look,
            shown: true,
            activated: true,
            frame: None,
            built_for: None,
        }
    }

    /// 窗口管理器给的状态：`bare` 是最大化、全屏、平铺（贴满，不画外框）。
    pub(crate) fn configure(&mut self, bare: bool, activated: bool) {
        self.shown = !bare;
        self.activated = activated;
    }

    /// 内容外面留多宽（逻辑像素）；不画外框、只描边时是 0。
    pub(crate) fn margin(&self) -> u32 {
        match (self.shown, self.look) {
            (true, Look::Shadowed) => MARGIN,
            _ => 0,
        }
    }

    /// 圆角让开的那一块有多大（逻辑像素）；不画外框时内容是直角，是 0。
    pub(crate) fn corner(&self, style: &FrameStyle) -> u32 {
        match self.margin() {
            0 => 0,
            _ => (style.radius * CORNER_EXTENT).ceil() as u32,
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
        let border = (BORDER * factor) as f32;
        let geometry = match self.look {
            Look::Shadowed => FrameGeometry {
                margin,
                radius: (f64::from(style.radius) * factor) as f32,
                sigma: (SHADOW_SIGMA * factor) as f32,
                offset: (SHADOW_OFFSET * factor).round() as i32,
                border,
            },
            // 阴影随便多大：颜色是透明的（[`Self::colors`]）。
            Look::Inset => FrameGeometry {
                margin,
                radius: 0.0,
                sigma: 1.0,
                offset: 0,
                border: border.round().max(1.0),
            },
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
        let shadow = match (self.look, self.activated) {
            (Look::Inset, _) => Color::TRANSPARENT,
            (Look::Shadowed, true) => style.shadow,
            (Look::Shadowed, false) => style.shadow.with_alpha(style.shadow.a * INACTIVE_SHADOW),
        };
        (style.border, shadow)
    }

    /// 指针（窗口上的逻辑坐标）落在哪。`content` 是内容的逻辑尺寸，`margin` 是外框的物理宽度。
    pub(crate) fn zone(
        &self,
        (x, y): (f64, f64),
        content: (u32, u32),
        factor: f64,
        margin: i32,
    ) -> Zone {
        let edge = f64::from(self.margin());
        let inside = match (self.shown, self.look) {
            (true, Look::Inset) => INSET_REACH,
            _ => 0.0,
        };
        let (width, height) = (f64::from(content.0), f64::from(content.1));
        let left = x < edge + inside;
        let right = x >= edge + width - inside;
        let top = y < edge + inside;
        let bottom = y >= edge + height - inside;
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
            Edge::TopLeft
        } else if near_top && near_right && (top || right) {
            Edge::TopRight
        } else if near_bottom && near_left && (bottom || left) {
            Edge::BottomLeft
        } else if near_bottom && near_right && (bottom || right) {
            Edge::BottomRight
        } else if top {
            Edge::Top
        } else if bottom {
            Edge::Bottom
        } else if left {
            Edge::Left
        } else {
            Edge::Right
        })
    }
}

/// 外框和它这一帧的颜色。
pub(crate) struct Decorated<'a> {
    pub(crate) frame: &'a Frame,
    pub(crate) border: Color,
    pub(crate) shadow: Color,
}

impl Decorated<'_> {
    /// 整个窗口坐标 `region` 那块放进 `target`（一行窗口那么宽）：内容外面只有阴影，内容里交给外框合成。
    pub(crate) fn compose(&self, canvas: &Canvas, region: Rect, target: &mut [u8]) {
        self.frame.compose_margins(region, target, self.shadow);
        let content = self.frame.content();
        let inside = region.intersect(content);
        if !inside.is_empty() {
            self.frame.compose(
                canvas,
                inside.translate(-content.x, -content.y),
                target,
                self.border,
                self.shadow,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use tondo::{Canvas, Color, FrameStyle, Rect, Size};

    use super::{Decorated, Decoration, Edge, Look, Zone};

    fn zone(decoration: &Decoration, x: f64, y: f64) -> Option<Edge> {
        match decoration.zone((x, y), (400, 300), 1.0, decoration.margin() as i32) {
            Zone::Edge(edge) => Some(edge),
            Zone::Content { .. } => None,
        }
    }

    #[test]
    fn edges_sit_in_the_shadow_ring_or_just_inside_when_there_is_none() {
        let shadowed = Decoration::new(Look::Shadowed);
        assert_eq!(zone(&shadowed, 20.0, 150.0), Some(Edge::Left));
        assert_eq!(zone(&shadowed, 30.0, 150.0), None, "内容的边上就是内容");
        assert_eq!(zone(&shadowed, 20.0, 20.0), Some(Edge::TopLeft));
        let mut inset = Decoration::new(Look::Inset);
        assert_eq!(inset.margin(), 0);
        assert_eq!(zone(&inset, 2.0, 150.0), Some(Edge::Left));
        assert_eq!(zone(&inset, 398.0, 298.0), Some(Edge::BottomRight));
        assert_eq!(zone(&inset, 6.0, 150.0), None);
        inset.configure(true, true);
        assert_eq!(zone(&inset, 2.0, 150.0), None, "最大化了贴满，边上也是内容");
    }

    /// 没有混合器时内容最外一圈描一条线，里面和角上都原样；最大化了不描。
    #[test]
    fn a_window_that_cannot_cast_a_shadow_still_shows_where_it_ends() {
        let content = Size {
            width: 60,
            height: 40,
        };
        let style = FrameStyle::default();
        let mut inset = Decoration::new(Look::Inset);
        assert!(inset.rebuild(content, 0, 1.0, &style));
        let (border, shadow) = inset.colors(&style);
        let mut canvas = Canvas::new(60, 40);
        let bounds = canvas.bounds();
        canvas
            .painter(bounds)
            .fill_rect(bounds, Color::hex(0xffffff));
        let mut window = vec![0; 60 * 40 * 4];
        let decorated = Decorated {
            frame: inset.frame().expect("描边"),
            border,
            shadow,
        };
        decorated.compose(&canvas, bounds, &mut window);
        for (index, pixel) in window.chunks(4).enumerate() {
            let at = Rect::new(index as i32 % 60, index as i32 / 60, 1, 1);
            let inside = bounds.inset(1).intersects(at);
            assert_eq!(pixel[3], 255, "没有混合器，处处不透明");
            assert_eq!(pixel[0] == 255, inside, "{at:?}");
        }
        inset.configure(true, true);
        assert!(inset.rebuild(content, 0, 1.0, &style), "拿掉了要重画");
        assert!(inset.frame().is_none());
    }
}
