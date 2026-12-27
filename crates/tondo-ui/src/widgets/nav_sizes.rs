//! 侧栏里各样东西多大、隔多远（逻辑像素）。应用自己画的行、侧栏顶上的按钮照这里的对齐。

/// 导航顶上留的。
pub const TOP: f32 = 4.0;
pub const ROW_HEIGHT: f32 = 32.0;
pub const ROW_GAP: f32 = 2.0;
pub const CAPTION_HEIGHT: f32 = 28.0;
/// 灰字那一行：是上面几项的补充，比一项矮。
pub const NOTE_HEIGHT: f32 = 26.0;
/// 应用自己画的一行：放得下输入框。
pub const DRAWN_HEIGHT: f32 = 40.0;
/// 小标题离上一组多远；上一组收着时几个小标题挨着，和行间一样。
pub const GROUP_GAP: f32 = 12.0;
/// 没有小标题的组离上一组多远：组和组只靠留白分开（设置窗口的分类栏）。
pub const QUIET_GAP: f32 = 12.0;
/// 小标题、图标离左边，个数离右边。
pub const INSET: f32 = 12.0;
pub const ICON: f32 = 18.0;
pub const ICON_GAP: f32 = 10.0;
/// 名字离左边。
pub const LABEL: f32 = INSET + ICON + ICON_GAP;
/// 图标、颜色点的中线离左边；右边的「+」、箭头的中线离右边。
pub const AXIS: f32 = INSET + ICON / 2.0;
/// 颜色点。
pub const DOT: f32 = 10.0;
/// 下一层往里缩多少：看得出是下一层就行，侧栏窄，再多名字就被截了。
pub const LEVEL_INDENT: f32 = 16.0;
