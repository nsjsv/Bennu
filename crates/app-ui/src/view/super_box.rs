//! 超级输入框的尺寸：命令输出那一栏放得下几个字。

use bennu_theme::typography::CAPTION_SIZE;


pub(super) const SUPER_BOX_WIDTH: f32 = 560.0;

/// 框的留白，和结果面板（输出所在）的左右留白。
const BOX_PADDING: f32 = 8.0;
const PANEL_PADDING: [f32; 2] = [4.0, 8.0];

/// 框里输出那一栏放得下几个等宽字：命令的终端就这么宽，输出在框里不再折行。
pub(crate) fn super_box_output_columns() -> usize {
    let width = SUPER_BOX_WIDTH - 2.0 * (BOX_PADDING + PANEL_PADDING[1]);
    (width / (CAPTION_SIZE * bennu_theme::font_families::monospace_advance_em())).floor() as usize
}
