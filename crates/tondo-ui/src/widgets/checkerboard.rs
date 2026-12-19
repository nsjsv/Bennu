//! 透明图片底下垫的棋盘格：看得出哪里是透明的。照 macOS「预览」的做法，浅灰深灰相间的小方格，深浅主题一样（垫的是
//! 图片的底，不是界面的底）。只画露出来的那些格子：放大后的图片上万像素宽，整张画是几十万个方块。

use tondo::{Color, Painter, Rect};

use crate::units::{Constraints, Extent, Frame, Length};
use crate::widget::{newer, Change, LayoutCx, PaintCx, Widget};

/// 一格多大（逻辑像素）。
const SQUARE: f32 = 8.0;
const LIGHT: Color = Color::rgba(0.93, 0.93, 0.93, 1.0);
const DARK: Color = Color::rgba(0.80, 0.80, 0.80, 1.0);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Checkerboard {
    frame: Frame,
}

/// 铺满给的地方的棋盘格；格子从左上角数起，跟着它走。
pub fn checkerboard() -> Checkerboard {
    Checkerboard {
        frame: Frame::default(),
    }
}

impl Checkerboard {
    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.frame.width = width.into();
        self
    }

    pub fn height(mut self, height: impl Into<Length>) -> Self {
        self.frame.height = height.into();
        self
    }
}

impl<S: 'static> Widget<S> for Checkerboard {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Checkerboard = newer(newer_widget);
        let change = Change::layout_if(&self.frame, &incoming.frame);
        *self = incoming;
        change
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        constraints.fit(self.frame, Extent::ZERO, cx.scale())
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        paint_squares(painter, cx.bounds, cx.bounds, cx.scale);
    }
}

/// 在 `area` 里画棋盘格，格子从 `board` 的左上角数起（放大的图片上，格子跟着图片走）。只画露出来的格子。
pub(crate) fn paint_squares(painter: &mut Painter, board: Rect, area: Rect, scale: f32) {
    let shown = area.intersect(board).intersect(painter.clip());
    if shown.is_empty() {
        return;
    }
    painter.fill_rect(shown, LIGHT);
    let square = (SQUARE * scale).round().max(1.0) as i32;
    let first_column = (shown.x - board.x) / square;
    let first_row = (shown.y - board.y) / square;
    let last_column = (shown.right() - board.x + square - 1) / square;
    let last_row = (shown.bottom() - board.y + square - 1) / square;
    for row in first_row..last_row {
        // 每行从深的那格起，一格隔一格。
        let mut column = first_column + (first_column + row) % 2;
        while column < last_column {
            let cell = Rect::new(
                board.x + column * square,
                board.y + row * square,
                square,
                square,
            )
            .intersect(shown);
            painter.fill_rect(cell, DARK);
            column += 2;
        }
    }
}

crate::into_element!(Checkerboard);
