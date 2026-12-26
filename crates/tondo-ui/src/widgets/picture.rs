//! 图片和 SVG 图标：按显示的物理尺寸缩好存在控件里，尺寸、缩放变了才重缩。同一张图缩到同样
//! 大小的结果同时显示着的控件共用（网格里几十格轮着用几张缩略图，只缩那几张）。

use std::collections::HashMap;

use tondo::{Image, ImageWatch, Painter, Resample, Svg};

use crate::theme::Corner;
use crate::units::{Constraints, Extent, Frame, Length};
use crate::widget::{newer, Change, LayoutCx, PaintCx, Widget};

/// 图片和给它的地方比例不一样时怎么放。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fit {
    /// 整张放进去，两边留空（预览）。
    #[default]
    Contain,
    /// 铺满，多出来的两边裁掉（缩略图）。
    Cover,
    /// 拉满：横竖各缩各的，不管比例（声谱图这种横着是时间、竖着是频率的图）。
    Stretch,
}

impl Fit {
    /// 原来 `natural` 大的图放进 `room`：缩成多宽、多高，左上角在哪（铺满时是负的）。
    fn place(self, natural: Extent, room: Extent) -> ((u32, u32), (i32, i32)) {
        let finite = |ratio: f32| if ratio.is_finite() { ratio } else { 0.0 };
        let (across, down) = (
            finite(room.width / natural.width),
            finite(room.height / natural.height),
        );
        let (ratio_x, ratio_y) = match self {
            Fit::Contain => (across.min(down), across.min(down)),
            Fit::Cover => (across.max(down), across.max(down)),
            Fit::Stretch => (across, down),
        };
        let (width, height) = (
            (natural.width * ratio_x).round() as u32,
            (natural.height * ratio_y).round() as u32,
        );
        let offset = (
            ((room.width - width as f32) / 2.0).round() as i32,
            ((room.height - height as f32) / 2.0).round() as i32,
        );
        ((width, height), offset)
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Source {
    Image(Image),
    Svg(Svg),
}

impl Source {
    /// 自己的大小（逻辑像素）：图片一个像素算一个逻辑像素，SVG 按它自己说的。
    fn natural(&self) -> (f32, f32) {
        match self {
            Source::Image(image) => (image.width() as f32, image.height() as f32),
            Source::Svg(svg) => svg.size(),
        }
    }
}

/// 缩好的图，所有控件共用。认图按地址：同一份像素、同一棵 SVG。
///
/// 图片只在还有控件显示着时算数，这里不留着：动图、换着看的照片每张都是新的，留着就越攒越多。图标就那么些、画一次又比缩一张图贵，
/// 滚出去再滚回来还用得上，留着。
#[derive(Default)]
pub(crate) struct ScaledPictures {
    images: HashMap<Key, ScaledImage>,
    /// 图片满这么多张时扫掉没人显示的。
    sweep_at: usize,
    icons: HashMap<Key, (Svg, Image)>,
    icon_bytes: usize,
}

/// 哪一份、多宽、多高（物理像素）。
type Key = (usize, u32, u32);

/// 盯着原图是因为地址只在它活着时才认得准：没了以后会被别的图拿去。
struct ScaledImage {
    source: ImageWatch,
    scaled: ImageWatch,
}

impl ScaledImage {
    fn of(&self, source: &Image) -> Option<Image> {
        self.scaled.image().filter(|_| self.source.sees(source))
    }

    fn is_shown(&self) -> bool {
        self.source.is_alive() && self.scaled.is_alive()
    }
}

/// 留着的图标一共超过这么多就清空重来：一屏几十种图标、几种大小用不到一半。
const MAX_ICON_BYTES: usize = 8 << 20;
/// 图片至少满这么多张才扫一遍。
const FEWEST_SWEPT: usize = 64;

impl ScaledPictures {
    fn get(&mut self, source: &Source, width: u32, height: u32) -> Image {
        match source {
            Source::Image(image) => self.image(image, width, height),
            Source::Svg(svg) => self.icon(svg, width, height),
        }
    }

    fn image(&mut self, source: &Image, width: u32, height: u32) -> Image {
        let key = (source.identity(), width, height);
        if let Some(shown) = self.images.get(&key).and_then(|entry| entry.of(source)) {
            return shown;
        }
        if self.images.len() >= self.sweep_at.max(FEWEST_SWEPT) {
            self.images.retain(|_, entry| entry.is_shown());
            self.sweep_at = self.images.len() * 2;
        }
        let scaled = source.scaled(width, height);
        let entry = ScaledImage {
            source: source.watch(),
            scaled: scaled.watch(),
        };
        self.images.insert(key, entry);
        scaled
    }

    fn icon(&mut self, svg: &Svg, width: u32, height: u32) -> Image {
        let key = (svg.identity(), width, height);
        if let Some((_, image)) = self.icons.get(&key) {
            return image.clone();
        }
        let image = svg.render(width, height);
        self.icon_bytes += image.premultiplied_pixels().len();
        if self.icon_bytes > MAX_ICON_BYTES {
            self.icons.clear();
            self.icon_bytes = image.premultiplied_pixels().len();
        }
        self.icons.insert(key, (svg.clone(), image.clone()));
        image
    }
}

pub struct Picture {
    source: Source,
    fit: Fit,
    /// 圆角（逻辑像素）。
    corner: Corner,
    frame: Frame,
    /// 按现在的大小缩好的图，和它左上角离控件左上角多远（物理像素，铺满时是负的）。
    shown: Option<(Image, (i32, i32))>,
    /// `shown` 缩得粗（[`LayoutCx::in_passing`]），停下来要重缩。
    rough: bool,
}

/// 显示一张图片（应用解好码交进来）。
pub fn image(image: Image) -> Picture {
    picture(Source::Image(image))
}

/// 显示一个 SVG 图标，按显示的大小画，任何缩放下都清楚。
pub fn svg(svg: Svg) -> Picture {
    picture(Source::Svg(svg))
}

fn picture(source: Source) -> Picture {
    Picture {
        source,
        fit: Fit::default(),
        corner: Corner::Square,
        frame: Frame::default(),
        shown: None,
        rough: false,
    }
}

impl Picture {
    pub fn fit(mut self, fit: Fit) -> Self {
        self.fit = fit;
        self
    }

    pub fn corner(mut self, corner: Corner) -> Self {
        self.corner = corner;
        self
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.frame.width = width.into();
        self
    }

    pub fn height(mut self, height: impl Into<Length>) -> Self {
        self.frame.height = height.into();
        self
    }
}

impl<S: 'static> Widget<S> for Picture {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Picture = newer(newer_widget);
        let mut change = Change::layout_if(&self.frame, &incoming.frame)
            | Change::paint_if(&self.corner, &incoming.corner);
        if self.source != incoming.source || self.fit != incoming.fit {
            self.shown = None;
            change |= Change::LAYOUT | Change::PAINT;
        }
        self.source = incoming.source;
        self.fit = incoming.fit;
        self.corner = incoming.corner;
        self.frame = incoming.frame;
        change
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let (natural_width, natural_height) = self.source.natural();
        let natural = Extent::new(cx.px(natural_width), cx.px(natural_height));
        let own = constraints.fit(self.frame, natural, cx.scale());
        let mut placed = self.fit.place(natural, own);
        // 从大图那里飞回来的，自己这点像素拉到那么大是糊的。
        let sharper = match &self.source {
            Source::Image(image) if placed.0 .0 > image.width() => cx
                .picture_left()
                .filter(|left| left.width() > image.width()),
            Source::Image(_) | Source::Svg(_) => None,
        };
        if let Some(sharper) = sharper {
            let natural = Extent::new(sharper.width() as f32, sharper.height() as f32);
            placed = self.fit.place(natural, own);
        }
        let ((width, height), offset) = placed;
        let was_rough = std::mem::replace(&mut self.rough, cx.is_in_passing());
        let fresh = was_rough != self.rough
            || self
                .shown
                .as_ref()
                .is_none_or(|(image, _)| (image.width(), image.height()) != (width, height));
        if fresh {
            let scaled = match (&self.source, self.rough) {
                (Source::Image(own), true) => {
                    let image = sharper.unwrap_or(own);
                    let whole = [
                        0.0,
                        0.0,
                        f64::from(image.width()),
                        f64::from(image.height()),
                    ];
                    image.region_scaled(whole, width, height, Resample::Quick)
                }
                (Source::Image(_), false) | (Source::Svg(_), _) => {
                    cx.shared.pictures.get(&self.source, width, height)
                }
            };
            self.shown = Some((scaled, offset));
        } else if let Some((_, placed)) = &mut self.shown {
            *placed = offset;
        }
        own
    }

    fn picture(&self) -> Option<Image> {
        match &self.source {
            Source::Image(image) => Some(image.clone()),
            Source::Svg(_) => None,
        }
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        if let Some((image, (dx, dy))) = &self.shown {
            let bounds = cx.bounds;
            let origin = (bounds.x + dx, bounds.y + dy);
            // 圆角跟着露出来的那块走：放进去时是图片本身，铺满时是控件的框。
            let shown = tondo::Rect::new(
                origin.0,
                origin.1,
                image.width() as i32,
                image.height() as i32,
            )
            .intersect(bounds);
            let radius = cx
                .corner(self.corner)
                .min(shown.width.min(shown.height) as f32 / 2.0);
            painter.draw_image(image, origin, shown, radius);
        }
    }
}

crate::into_element!(Picture);

#[cfg(test)]
mod tests {
    use super::*;

    fn photo() -> Image {
        Image::from_rgba(64, 64, vec![200; 64 * 64 * 4]).expect("每像素四个字节")
    }

    /// 动图一帧接一帧、照片一张接一张：换下来的原图和缩好的都放掉，不攒着。
    #[test]
    fn a_picture_no_longer_shown_is_let_go() {
        let mut pictures = ScaledPictures::default();
        let mut shown = None;
        let mut gone = Vec::new();
        for _ in 0..300 {
            let photo = photo();
            let scaled = pictures.get(&Source::Image(photo.clone()), 32, 32);
            gone.extend([photo.watch(), scaled.watch()]);
            shown = Some((photo, scaled));
        }
        drop(shown);
        assert!(gone.iter().all(|watch| !watch.is_alive()));
        assert!(pictures.images.len() <= FEWEST_SWEPT, "没了的也不占着表");
    }

    #[test]
    fn a_picture_shown_in_many_places_is_scaled_once() {
        let mut pictures = ScaledPictures::default();
        let source = Source::Image(photo());
        let first = pictures.get(&source, 32, 32);
        let second = pictures.get(&source, 32, 32);
        assert_eq!(first.identity(), second.identity());
        assert_ne!(pictures.get(&source, 16, 16).identity(), first.identity());
    }

    #[test]
    #[allow(clippy::disallowed_methods, reason = "测试自己写的 SVG")]
    fn icons_stay_until_they_take_too_much() {
        let svg = Svg::parse(
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1 1"><rect width="1" height="1"/></svg>"#,
        )
        .expect("画得出");
        let mut pictures = ScaledPictures::default();
        let drawn = pictures.get(&Source::Svg(svg.clone()), 48, 48).identity();
        let again = pictures.get(&Source::Svg(svg.clone()), 48, 48).identity();
        assert_eq!(drawn, again);
        for side in 500..600 {
            pictures.get(&Source::Svg(svg.clone()), side, side);
        }
        assert!(pictures.icon_bytes <= MAX_ICON_BYTES);
    }
}
