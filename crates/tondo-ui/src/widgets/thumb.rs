//! 开关、滑块的圆钮：近白的一颗（[`Palette::thumb`]），底下垫一点影子，像一颗实在的钮。

use tondo::{Painter, Rect};

use crate::theme::Palette;

/// 圆钮（`edges` 是左、上、右、下，拉长、压扁时落在小数像素上）底下的影子：钮小，影子要比卡片的浓才看得
/// 出来。
pub(crate) fn shadow(
    painter: &mut Painter,
    edges: [f32; 4],
    radius: f32,
    scale: f32,
    palette: &Palette,
) {
    let caster = Rect::from_edges(
        edges[0].round() as i32,
        edges[1].round() as i32,
        edges[2].round() as i32,
        edges[3].round() as i32,
    );
    painter.draw_shadow(
        caster,
        scale.round().max(1.0) as i32,
        radius,
        (1.5 * scale).round().max(1.0),
        palette.shadow.with_alpha((palette.shadow.a * 2.5).min(0.5)),
    );
}
