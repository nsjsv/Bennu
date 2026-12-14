//! X11 上自己画的窗口外框：应用自己画标题栏，请窗口管理器别再画它的（`_MOTIF_WM_HINTS`）；阴影、边框、圆角
//! 和 Wayland 上一样自己画（见 `crate::decoration`），告诉窗口管理器阴影那一圈不算窗口（`_GTK_FRAME_EXTENTS`：
//! 贴边、最大化、摆位置按内容算），阴影外圈点了穿过去（XShape 的输入区域）。
//!
//! 画阴影要混合器开着、窗口能透明、窗口管理器认 `_GTK_FRAME_EXTENTS`（不认的会把阴影当成窗口的一部分贴边）；
//! 少一样就不留外圈，内容贴满窗口，边上往里一小条拖着改大小。建窗口时看一次：混合器半路开、关的，新开的窗口
//! 跟上。

use tondo::{Backdrop, Color, Damage, FrameStyle, Rect, Size};
use x11rb::errors::ReplyOrIdError;
use x11rb::properties::WmSizeHints;
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{AtomEnum, ClipOrdering, ConnectionExt as _, PropMode, Rectangle};
use x11rb::wrapper::ConnectionExt as _;

use super::client::Client;
use crate::decoration::{Decorated, Decoration, Edge, Look, Zone, RESIZE_REACH};

/// `_MOTIF_WM_HINTS` 里「只说装饰」的那一位，装饰给 0：窗口管理器不画标题栏和边。
const MOTIF_DECORATIONS: u32 = 1 << 1;

pub(crate) struct WindowFrame {
    pub(crate) decoration: Decoration,
    /// 外框的物理宽度（内容离窗口左上角多远）；不画外框时是 0。
    pub(crate) margin: i32,
    /// 窗口管理器给的 X 窗口大小（含外框）。
    pub(crate) outer: (u32, u32),
    /// 上一帧外框用的边框色、阴影色：变了要整面重交。
    colors: Option<(Color, Color)>,
    /// 下一帧整面重交（外框建了新的、换了颜色、露出来了）。
    stale: bool,
    /// 告诉过窗口管理器、混合器的。变了才重说。
    announced: Option<Announced>,
    /// 指针在外框的哪条边上（显示改大小的箭头、按下就拖这条边）。
    pub(crate) edge: Option<Edge>,
    /// 指针在内容里：离开内容时要告诉应用一次。
    pub(crate) pointer_in_content: bool,
    /// 在内容里按下、还没松开：拖到外框上也算内容的（拖滑块、选字）。
    pub(crate) content_grab: bool,
}

/// 告诉窗口管理器、混合器的外框宽度（物理像素）、内容大小、窗口底、最小尺寸（不含外框）。
#[derive(Clone, Copy, PartialEq)]
struct Announced {
    margin: i32,
    content: (u32, u32),
    backdrop: Backdrop,
    min_size: (u32, u32),
}

impl WindowFrame {
    /// 外框要整面重交。
    pub(crate) fn invalidate(&mut self) {
        self.stale = true;
    }

    /// 按应用现在的外框样子建好外框、定好颜色，返回这一帧要重交的区域（窗口坐标）：内容里变了的挪到外框
    /// 里面，外框换了就是整面。不画外框时是空的，内容原样交。
    pub(crate) fn refresh(
        &mut self,
        style: &FrameStyle,
        content: Size,
        factor: f64,
        damage: &Damage,
    ) -> Vec<Rect> {
        let rebuilt = self.decoration.rebuild(content, self.margin, factor, style);
        let colors = self.decoration.colors(style);
        if rebuilt || self.colors != Some(colors) {
            self.colors = Some(colors);
            self.stale = true;
        }
        let Some(frame) = self.decoration.frame() else {
            return Vec::new();
        };
        if std::mem::take(&mut self.stale) {
            let size = frame.surface_size();
            return vec![Rect::new(0, 0, size.width as i32, size.height as i32)];
        }
        damage
            .rects()
            .iter()
            .map(|rect| rect.translate(self.margin, self.margin))
            .collect()
    }

    /// 带外框交时的外框和颜色；不画外框时没有。
    pub(crate) fn decorated(&self) -> Option<Decorated<'_>> {
        let (border, shadow) = self.colors?;
        Some(Decorated {
            frame: self.decoration.frame()?,
            border,
            shadow,
        })
    }
}

impl Client {
    /// 新窗口的外框：全屏开的先不画。
    pub(crate) fn new_frame(&self, fullscreen: bool) -> WindowFrame {
        let shadowed = self.visual.depth == 32 && self.wm_knows_frames && self.composited();
        let look = match shadowed {
            true => Look::Shadowed,
            false => Look::Inset,
        };
        let mut decoration = Decoration::new(look);
        decoration.configure(fullscreen, true);
        WindowFrame {
            margin: self.to_physical(decoration.margin()),
            decoration,
            outer: (0, 0),
            colors: None,
            stale: true,
            announced: None,
            edge: None,
            pointer_in_content: false,
            content_grab: false,
        }
    }

    fn to_physical(&self, logical: u32) -> i32 {
        (f64::from(logical) * self.scale).round() as i32
    }

    /// 请窗口管理器别画它的标题栏和边（建窗口时、映射以前）。
    pub(crate) fn hide_window_manager_frame(
        &self,
        xid: x11rb::protocol::xproto::Window,
    ) -> Result<(), ReplyOrIdError> {
        let hints = self.atoms._MOTIF_WM_HINTS;
        self.conn.change_property32(
            PropMode::REPLACE,
            xid,
            hints,
            hints,
            &[MOTIF_DECORATIONS, 0, 0, 0, 0],
        )?;
        Ok(())
    }

    /// 窗口管理器给了 X 窗口新的大小，或者外框宽度变了（最大化、全屏、换了缩放）：内容的尺寸跟上，变了告诉
    /// 应用；外框的事告诉窗口管理器。
    pub(crate) fn fit_content(&mut self, index: usize) -> Result<(), ReplyOrIdError> {
        let margin = self.to_physical(self.windows[index].frame.decoration.margin());
        let top = &mut self.windows[index];
        if margin != top.frame.margin {
            top.frame.margin = margin;
            top.frame.stale = true;
            top.exposed = true;
            top.woken = true;
        }
        let (width, height) = top.frame.outer;
        let inner = |outer: u32| outer.saturating_sub(2 * margin as u32).max(1);
        let content = (inner(width), inner(height));
        if content != top.size() {
            top.output.resize(content.0, content.1);
            top.exposed = true;
            top.woken = true;
            let size = Size {
                width: content.0,
                height: content.1,
            };
            self.app.configure(top.id, size, self.scale);
        }
        self.announce_frame(index)?;
        self.window_moved(index);
        Ok(())
    }

    /// 外框宽度、内容大小、窗口底、最小尺寸变了时告诉窗口管理器和混合器：阴影那一圈多宽、哪里接输入、
    /// 哪里不透明、哪里模糊后面，最小多大（含外框）。
    pub(crate) fn announce_frame(&mut self, index: usize) -> Result<(), ReplyOrIdError> {
        let top = &self.windows[index];
        let (margin, content, backdrop) = (top.frame.margin, top.size(), top.spec.backdrop);
        let min_size = self.physical(top.spec.min_size);
        let wanted = Some(Announced {
            margin,
            content,
            backdrop,
            min_size,
        });
        if top.frame.announced == wanted {
            return Ok(());
        }
        let (xid, conn, atoms) = (top.xid, &*self.conn, &self.atoms);
        let extents = [margin as u32; 4];
        conn.change_property32(
            PropMode::REPLACE,
            xid,
            atoms._GTK_FRAME_EXTENTS,
            AtomEnum::CARDINAL,
            &extents,
        )?;
        let mut hints = WmSizeHints::new();
        let with_frame = |value: u32| (value + 2 * margin as u32) as i32;
        hints.min_size = Some((with_frame(min_size.0), with_frame(min_size.1)));
        hints.set_normal_hints(conn, xid)?;
        // 输入区域：内容外面只留拖着改大小的那一圈。不画外框时整个窗口都接。
        match margin {
            0 => conn.shape_mask(shape::SO::SET, shape::SK::INPUT, xid, 0, 0, x11rb::NONE)?,
            _ => {
                let reach = self.to_physical(RESIZE_REACH).min(margin);
                let area = Rectangle {
                    x: (margin - reach) as i16,
                    y: (margin - reach) as i16,
                    width: (content.0 + 2 * reach as u32) as u16,
                    height: (content.1 + 2 * reach as u32) as u16,
                };
                conn.shape_rectangles(
                    shape::SO::SET,
                    shape::SK::INPUT,
                    ClipOrdering::UNSORTED,
                    xid,
                    0,
                    0,
                    &[area],
                )?
            }
        };
        // 内容去掉四个圆角的那块：横竖两条（x、y、宽、高各一组）。
        let corner = self.to_physical(top.frame.decoration.corner(&self.app.frame_style()));
        let (width, height) = (content.0 as i32, content.1 as i32);
        let cross: Vec<u32> = [
            [margin, margin + corner, width, height - 2 * corner],
            [margin + corner, margin, width - 2 * corner, height],
        ]
        .iter()
        .flatten()
        .map(|value| (*value).max(0) as u32)
        .collect();
        for (property, wanted) in [
            (atoms._NET_WM_OPAQUE_REGION, backdrop == Backdrop::Opaque),
            (
                atoms._KDE_NET_WM_BLUR_BEHIND_REGION,
                backdrop == Backdrop::Blurred,
            ),
        ] {
            match wanted {
                true => conn.change_property32(
                    PropMode::REPLACE,
                    xid,
                    property,
                    AtomEnum::CARDINAL,
                    &cross,
                )?,
                false => conn.delete_property(xid, property)?,
            };
        }
        self.windows[index].frame.announced = wanted;
        Ok(())
    }

    /// 窗口 `index` 上的一点（X 窗口坐标）：落在内容里换成内容坐标；落在外框上返回 `None`，记下拖哪条边
    /// （换光标），指针离开内容时告诉应用一次。在内容里按着时一直算内容的。
    pub(crate) fn content_point(&mut self, index: usize, x: i16, y: i16) -> Option<(f64, f64)> {
        let top = &self.windows[index];
        let margin = f64::from(top.frame.margin);
        let (x, y) = (f64::from(x), f64::from(y));
        let zone = match top.frame.content_grab {
            true => Zone::Content {
                x: x - margin,
                y: y - margin,
            },
            false => {
                let factor = self.scale;
                let (width, height) = top.size();
                let logical = |value: u32| (f64::from(value) / factor).round() as u32;
                top.frame.decoration.zone(
                    (x / factor, y / factor),
                    (logical(width), logical(height)),
                    factor,
                    top.frame.margin,
                )
            }
        };
        let window = top.id;
        let frame = &mut self.windows[index].frame;
        match zone {
            Zone::Content { x, y } => {
                frame.edge = None;
                frame.pointer_in_content = true;
                Some((x, y))
            }
            Zone::Edge(edge) => {
                frame.edge = Some(edge);
                if std::mem::take(&mut frame.pointer_in_content) {
                    self.dispatch_input(window, tondo::InputEvent::PointerLeft);
                }
                None
            }
        }
    }
}
