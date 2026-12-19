//! 视频画面：交进来的一帧按比例放进自己的地方，两边留空。转颜色、缩放都在画的时候做（显卡一路在着色器里，
//! CPU 画布按同一套公式），控件只记着这一帧、换帧时重画。

use tondo::{Painter, VideoFrame};

use crate::units::{Constraints, Extent, Frame, Length};
use crate::widget::{newer, Change, LayoutCx, PaintCx, Widget};

pub struct Video {
    frame: VideoFrame,
    size: Frame,
}

/// 显示一帧视频。自己的大小按帧的像素算（一个像素一个逻辑像素），一般给它 `fill()`。
pub fn video(frame: VideoFrame) -> Video {
    Video {
        frame,
        size: Frame::default(),
    }
}

impl Video {
    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.size.width = width.into();
        self
    }

    pub fn height(mut self, height: impl Into<Length>) -> Self {
        self.size.height = height.into();
        self
    }
}

impl<S: 'static> Widget<S> for Video {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Video = newer(newer_widget);
        let mut change = Change::layout_if(&self.size, &incoming.size);
        if self.frame.identity() != incoming.frame.identity() {
            // 帧大小变了（换了视频、换了出帧计划）自己的天然大小也变。
            if (self.frame.width(), self.frame.height())
                != (incoming.frame.width(), incoming.frame.height())
            {
                change |= Change::LAYOUT;
            }
            change |= Change::PAINT;
        }
        self.frame = incoming.frame;
        self.size = incoming.size;
        change
    }

    fn frame(&self) -> Frame {
        self.size
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let natural = Extent::new(
            cx.px(self.frame.width() as f32),
            cx.px(self.frame.height() as f32),
        );
        constraints.fit(self.size, natural, cx.scale())
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        painter.draw_video(&self.frame, cx.bounds);
    }
}

crate::into_element!(Video);
