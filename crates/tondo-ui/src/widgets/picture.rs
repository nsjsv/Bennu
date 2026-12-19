//! 图片和 SVG 图标：按显示的物理尺寸缩好存在控件里，尺寸、缩放变了才重缩。同一张图缩到同样
//! 大小的结果所有控件共用（网格里几十格轮着用几张缩略图，只缩那几张）。

use std::collections::HashMap;

use tondo::{Image, Painter, Svg};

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

    fn at(&self, width: u32, height: u32) -> Image {
        match self {
            Source::Image(image) => image.scaled(width, height),
            Source::Svg(svg) => svg.render(width, height),
        }
    }

    /// 认图用的：同一份像素（或同一棵 SVG）。
    fn identity(&self) -> usize {
        match self {
            Source::Image(image) => image.identity(),
            Source::Svg(svg) => svg.identity(),
        }
    }
}

/// 缩好的图，所有控件共用。键里的地址只在原图还活着时有意义：值里留着原图，它就不会被释放、
/// 地址也不会被别的图拿去。
#[derive(Default)]
pub(crate) struct ScaledPictures {
    shown: HashMap<(usize, u32, u32), (Source, Image)>,
}

/// 存的缩好的图超过这么多张就清空重来。
const MAX_SCALED: usize = 512;

impl ScaledPictures {
    fn get(&mut self, source: &Source, width: u32, height: u32) -> Image {
        let key = (source.identity(), width, height);
        if self.shown.len() >= MAX_SCALED && !self.shown.contains_key(&key) {
            self.shown.clear();
        }
        let (_, image) = self
            .shown
            .entry(key)
            .or_insert_with(|| (source.clone(), source.at(width, height)));
        image.clone()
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
        // 按比例放进（或铺满）自己的大小；拉满的横竖各缩各的。
        let finite = |ratio: f32| if ratio.is_finite() { ratio } else { 0.0 };
        let (across, down) = (
            finite(own.width / natural.width),
            finite(own.height / natural.height),
        );
        let (ratio_x, ratio_y) = match self.fit {
            Fit::Contain => (across.min(down), across.min(down)),
            Fit::Cover => (across.max(down), across.max(down)),
            Fit::Stretch => (across, down),
        };
        let (width, height) = (
            (natural.width * ratio_x).round() as u32,
            (natural.height * ratio_y).round() as u32,
        );
        let offset = (
            ((own.width - width as f32) / 2.0).round() as i32,
            ((own.height - height as f32) / 2.0).round() as i32,
        );
        let fresh = self
            .shown
            .as_ref()
            .is_none_or(|(image, _)| (image.width(), image.height()) != (width, height));
        if fresh {
            self.shown = Some((cx.shared.pictures.get(&self.source, width, height), offset));
        } else if let Some((_, placed)) = &mut self.shown {
            *placed = offset;
        }
        own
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
