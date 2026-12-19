//! 能放大、拖着看的一张图（预览里的图片）：适应大小时整张放进来正中，放大以后按偏移摆，只缩看得见的那一块
//! （放到几十倍也只算一屏的像素）。缩放像 Telegram、macOS「预览」那样滑过去，不一下跳到；拖着走时紧跟手指。
//! 动着的那几帧用快的双线性缩，停下来换成清楚的。
//!
//! 缩放和偏移由应用定（照 [`zoom`](ZoomImage::zoom) 给的画），手势另由 [`crate::gestures`] 接。

use tondo::{Image, Painter, Rect, Resample, Spring, SpringParams};

use super::checkerboard::paint_squares;
use crate::units::{Constraints, Extent, Frame, Length};
use crate::widget::{newer, Animation, Change, LayoutCx, PaintCx, Widget};

/// 从上一个样子滑到新样子的进度（0 到 1）：和别的移动一个手感，不冲过头（放大的图冲过头再缩回来看着晕）。
/// 倍数和偏移按同一个进度一起走：围着指针放大时，指针下面那一点一路不动。
const GLIDE: SpringParams = SpringParams {
    rest: 0.0005,
    ..SpringParams::MOTION
};

/// 怎么摆：放大多少（1 是整张放进来）、中心离正中偏多少（逻辑像素）。
#[derive(Clone, Copy, Debug, PartialEq)]
struct Placement {
    scale: f32,
    offset: (f32, f32),
}

const FIT: Placement = Placement {
    scale: 1.0,
    offset: (0.0, 0.0),
};

impl Placement {
    fn toward(self, other: Placement, progress: f32) -> Placement {
        let mix = |from: f32, to: f32| from + (to - from) * progress;
        Placement {
            scale: mix(self.scale, other.scale),
            offset: (
                mix(self.offset.0, other.offset.0),
                mix(self.offset.1, other.offset.1),
            ),
        }
    }
}

/// 盖在整张图上面的一块更清楚的（超大图放大后读进来的块、SVG 看得见那部分的渲染）：图和它占整张图的哪一部分
/// （左、上、右、下，0 到 1）。
type Piece = (Image, [f32; 4]);

const WHOLE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

pub struct ZoomImage {
    image: Option<Image>,
    pieces: Vec<Piece>,
    /// 图的长宽比（宽、高）：原图还没到、先画占位小图时也按原图的比例摆。
    aspect: (f32, f32),
    target: Placement,
    /// 这一下直接到（拖着走时），不滑过去。
    instant: bool,
    pixelated: bool,
    /// 放大到比这么多像素宽还宽时按像素块画（原图多宽）。
    pixels_beyond: Option<u32>,
    checkered: bool,
    frame: Frame,
    /// 从哪个样子滑过来、滑到哪个样子、走到哪了。
    from: Placement,
    to: Placement,
    progress: Spring,
    /// 新建以后还没摆过：头一次直接摆到位。
    placed: bool,
    shown: Option<Shown>,
}

/// 排好版的样子（相对控件左上角的物理像素）。
struct Shown {
    /// 整张图摆在哪（放大后比控件大得多，大部分在外面）。
    board: Rect,
    /// 缩好的露出来的那些块（整张图在最前面），和各自摆在哪。
    pictures: Vec<(Image, Rect)>,
    /// 按什么缩的：同样的位置、同样的图、同样的取法不重缩。
    key: ShownKey,
}

#[derive(PartialEq)]
struct ShownKey {
    pieces: Vec<(usize, [f32; 4])>,
    board: Rect,
    room: Rect,
    resample: Resample,
}

/// 一张能放大的图，`width : height` 是它（原图）的长宽比。
pub fn zoom_image(image: Option<Image>, width: f32, height: f32) -> ZoomImage {
    ZoomImage {
        image,
        pieces: Vec::new(),
        aspect: (width, height),
        target: FIT,
        instant: false,
        pixelated: false,
        pixels_beyond: None,
        checkered: false,
        frame: Frame {
            width: Length::Fill(1.0),
            height: Length::Fill(1.0),
        },
        from: FIT,
        to: FIT,
        progress: Spring::new(1.0, GLIDE),
        placed: false,
        shown: None,
    }
}

impl ZoomImage {
    /// 放大 `scale` 倍（相对整张放进来），中心偏 `(x, y)` 逻辑像素。
    pub fn zoom(mut self, scale: f32, x: f32, y: f32) -> Self {
        self.target = Placement {
            scale,
            offset: (x, y),
        };
        self
    }

    /// 盖在上面一块更清楚的：`image` 占整张图的 `area`（左、上、右、下，0 到 1）。先加的在下面。
    pub fn piece(mut self, image: Image, area: [f32; 4]) -> Self {
        self.pieces.push((image, area));
        self
    }

    /// 直接到，不滑过去：拖着走时紧跟指针。
    pub fn instant(mut self, instant: bool) -> Self {
        self.instant = instant;
        self
    }

    /// 按像素块放大，不插值（放大到超过原图的像素以后）。
    pub fn pixelated(mut self, pixelated: bool) -> Self {
        self.pixelated = pixelated;
        self
    }

    /// 放大（不是整张放进来）到比原图的 `width` 个像素还宽以后按像素块画：看得清一个个像素，不插值糊掉。
    /// 整张放进来时小图被拉大照旧平滑。
    pub fn pixels_beyond(mut self, width: Option<u32>) -> Self {
        self.pixels_beyond = width;
        self
    }

    /// 透明的地方垫棋盘格（格子跟着图走）。
    pub fn checkered(mut self, checkered: bool) -> Self {
        self.checkered = checkered;
        self
    }

    fn moving(&self) -> bool {
        !self.progress.is_settled()
    }

    /// 现在画成什么样。
    fn now(&self) -> Placement {
        self.from.toward(self.to, self.progress.value() as f32)
    }

    fn aim(&mut self) {
        if self.target == self.to && self.placed {
            return;
        }
        if self.instant || !self.placed {
            self.from = self.target;
            self.progress.jump_to(1.0);
        } else {
            // 从现在的样子起步，接着滑到新的。
            self.from = self.now();
            self.progress.jump_to(0.0);
            self.progress.set_target(1.0);
        }
        self.to = self.target;
        self.placed = true;
    }
}

/// `image` 占整张图（摆在 `board`）的 `area` 那部分，露在 `room` 里的那块缩好，和它摆在哪。块的边界按同一套
/// 取整，相邻两块正好接上，不留缝。
fn cut(
    image: &Image,
    [left, top, right, bottom]: [f32; 4],
    board: Rect,
    room: Rect,
    resample: Resample,
) -> Option<(Image, Rect)> {
    let edge =
        |from: i32, length: i32, fraction: f32| from + (length as f32 * fraction).round() as i32;
    let (x0, x1) = (
        edge(board.x, board.width, left),
        edge(board.x, board.width, right),
    );
    let (y0, y1) = (
        edge(board.y, board.height, top),
        edge(board.y, board.height, bottom),
    );
    let placed = Rect::new(x0, y0, x1 - x0, y1 - y0);
    let visible = placed.intersect(room);
    if visible.is_empty() || placed.width <= 0 || placed.height <= 0 {
        return None;
    }
    // 露出来那块对应这张图的哪一块（按它的像素，带小数）。
    let per_x = f64::from(image.width()) / f64::from(placed.width);
    let per_y = f64::from(image.height()) / f64::from(placed.height);
    let region = [
        f64::from(visible.x - placed.x) * per_x,
        f64::from(visible.y - placed.y) * per_y,
        f64::from(visible.width) * per_x,
        f64::from(visible.height) * per_y,
    ];
    let scaled = image.region_scaled(
        region,
        visible.width as u32,
        visible.height as u32,
        resample,
    );
    Some((scaled, visible))
}

/// 等比放进 `room`（物理像素），不取整。
fn contain(room: Extent, (width, height): (f32, f32)) -> (f32, f32) {
    if width <= 0.0 || height <= 0.0 {
        return (room.width, room.height);
    }
    let ratio = (room.width / width).min(room.height / height);
    (width * ratio, height * ratio)
}

impl<S: 'static> Widget<S> for ZoomImage {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: ZoomImage = newer(newer_widget);
        let mut change = Change::layout_if(&self.frame, &incoming.frame)
            | Change::paint_if(&self.checkered, &incoming.checkered);
        // 排版时才缩图：换了图、换了比例、换了取法都要重排，排出来的样子变了要重画。
        let looks = Change::LAYOUT | Change::PAINT;
        if self.image != incoming.image
            || self.pieces != incoming.pieces
            || self.aspect != incoming.aspect
            || self.pixelated != incoming.pixelated
            || self.pixels_beyond != incoming.pixels_beyond
        {
            change |= looks;
        }
        if self.target != incoming.target {
            change |= Change::ANIMATE | looks;
        }
        self.image = incoming.image;
        self.pieces = incoming.pieces;
        self.aspect = incoming.aspect;
        self.target = incoming.target;
        self.instant = incoming.instant;
        self.pixelated = incoming.pixelated;
        self.pixels_beyond = incoming.pixels_beyond;
        self.checkered = incoming.checkered;
        self.frame = incoming.frame;
        self.aim();
        change
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        if !self.placed {
            self.aim();
        }
        let own = constraints.fit(self.frame, Extent::ZERO, cx.scale());
        let (fit_width, fit_height) = contain(own, self.aspect);
        let Placement {
            scale,
            offset: (offset_x, offset_y),
        } = self.now();
        let (width, height) = (fit_width * scale, fit_height * scale);
        let x = own.width / 2.0 + cx.px(offset_x) - width / 2.0;
        let y = own.height / 2.0 + cx.px(offset_y) - height / 2.0;
        let board = Rect::new(
            x.round() as i32,
            y.round() as i32,
            width.round().max(1.0) as i32,
            height.round().max(1.0) as i32,
        );
        let room = Rect::new(0, 0, own.width.round() as i32, own.height.round() as i32);
        // 和原图一样宽以内算 1:1（倍数是浮点连乘出来的）。
        let past_pixels = self.to != FIT
            && self
                .pixels_beyond
                .is_some_and(|pixels| board.width as f32 > pixels as f32 * 1.005);
        let resample = match (self.moving(), self.pixelated || past_pixels) {
            (_, true) => Resample::Pixels,
            (true, false) => Resample::Quick,
            (false, false) => Resample::Smooth,
        };
        let pieces: Vec<(&Image, [f32; 4])> = self
            .image
            .iter()
            .map(|image| (image, WHOLE))
            .chain(self.pieces.iter().map(|(image, area)| (image, *area)))
            .collect();
        let key = ShownKey {
            pieces: pieces
                .iter()
                .map(|(image, area)| (image.identity(), *area))
                .collect(),
            board,
            room,
            resample,
        };
        if self.shown.as_ref().is_none_or(|shown| shown.key != key) {
            let pictures = pieces
                .iter()
                .filter_map(|(image, area)| cut(image, *area, board, room, resample))
                .collect();
            self.shown = Some(Shown {
                board,
                pictures,
                key,
            });
        }
        own
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let Some(shown) = &self.shown else {
            return;
        };
        let bounds = cx.bounds;
        let moved = |rect: Rect| {
            Rect::new(
                bounds.x + rect.x,
                bounds.y + rect.y,
                rect.width,
                rect.height,
            )
        };
        let board = moved(shown.board);
        if self.checkered {
            paint_squares(painter, board, bounds, cx.scale);
        }
        for (image, at) in &shown.pictures {
            let at = moved(*at);
            painter.draw_image(image, (at.x, at.y), at, 0.0);
        }
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        if !self.moving() {
            return Animation::IDLE;
        }
        self.progress.step(seconds);
        // 停下来那一帧也重排：换成清楚的缩法。
        Animation {
            change: Change::LAYOUT | Change::PAINT,
            running: self.moving(),
            ..Animation::IDLE
        }
    }
}

crate::into_element!(ZoomImage);
