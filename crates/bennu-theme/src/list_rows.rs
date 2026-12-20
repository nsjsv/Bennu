//! 列表视图的共同词汇：几何（默认档）、表头样式、连续选中的圆角。主程序列表与文件选择器的列表
//! 用这一份，两个窗口里的列表长得一样。

/// 缩略图槽边长（默认档）。
pub(crate) const LIST_THUMBNAIL_SIZE: f32 = 22.0;
/// 行高贴着缩略图槽推出：缩略图不会撑出行，默认档也保持紧凑；上下各留这么多空隙。
pub(crate) const LIST_ROW_VERTICAL_INSET: f32 = 3.0;
pub const LIST_ROW_HEIGHT: f32 = LIST_THUMBNAIL_SIZE + 2.0 * LIST_ROW_VERTICAL_INSET;
/// 搜索结果名字下面那行正文摘要的高度（默认档）。跟摘要字号（`CAPTION_SIZE`）走，不跟行高走：
/// 行高贴着缩略图槽，行再矮，摘要也得放得下一行字。
pub const LIST_SNIPPET_LINE_HEIGHT: f32 = 18.0;
/// 视口上下各多排这么多行。
pub const LIST_OVERSCAN_ROWS: usize = 16;
pub const LIST_ROW_PADDING: [u16; 2] = [0, 8];
pub(crate) const LIST_HEADER_PADDING: [u16; 2] = [4, 8];
pub(crate) const LIST_HEADER_CELL_HEIGHT: f32 = 24.0;
pub const LIST_HEADER_HEIGHT: f32 = LIST_HEADER_CELL_HEIGHT + LIST_HEADER_PADDING[0] as f32 * 2.0;

#[cfg(test)]
mod tests {

}
