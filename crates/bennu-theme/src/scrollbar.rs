//! 常驻细线滚动条：透明的原生 `Scrollable` 负责命中、拖动和偏移，本模块的
//! 包装 widget 每次 update 都从子 Scrollable 读当帧布局，再在其上画细线滑块；
//! 指针进入命中区或按住拖动时滑块展开。滑块几何只来自当帧布局，宿主不保存
//! 任何绘制用的视口缓存，内容骤变后也就不存在需要补刷的过期滑块。

/// 滑块最短长度：内容极长时滑块也不得小于该值，实际长度仍受轨道钳制。
pub(crate) const SCROLLBAR_MIN_THUMB_LENGTH: f32 = 28.0;

/// 滑块沿轨道的起点与长度（轨道坐标）：长度按视口占内容的比例（不短于
/// `SCROLLBAR_MIN_THUMB_LENGTH`），位置按 `offset / (content - viewport)` 映射到
/// `track - thumb`。自己处理拖动的滚动区（文本查看器）用它保证命中与画出的滑块一致。
pub fn scrollbar_thumb_span(
    offset: f32,
    viewport_extent: f32,
    content_extent: f32,
    track_length: f32,
) -> Option<(f32, f32)> {
    if !offset.is_finite()
        || !viewport_extent.is_finite()
        || !content_extent.is_finite()
        || !track_length.is_finite()
        || viewport_extent <= 0.0
        || content_extent <= viewport_extent
        || track_length <= 0.0
    {
        return None;
    }

    let ratio = (viewport_extent / content_extent).clamp(0.0, 1.0);
    let thumb_length = (track_length * ratio)
        .max(SCROLLBAR_MIN_THUMB_LENGTH.min(track_length))
        .min(track_length);
    let maximum_offset = (content_extent - viewport_extent).max(0.0);
    let scroll_progress = if maximum_offset > f32::EPSILON {
        (offset.clamp(0.0, maximum_offset) / maximum_offset).clamp(0.0, 1.0)
    } else {
        0.0
    };
    Some((
        scroll_progress * (track_length - thumb_length).max(0.0),
        thumb_length,
    ))
}

#[cfg(test)]
mod tests {

}
