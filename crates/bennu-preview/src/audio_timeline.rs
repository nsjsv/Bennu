//! 可点击跳转的进度图：波形或声谱图。按下、拖动发 `AudioPreviewSeekRequested`，松开发
//! `AudioPreviewSeekCommitted`，和滑杆是同一套消息，跳转的节流（松手才起新流）不用另写。





/// 每根竖条代表的那几段里最响的一段；竖条比段多时（短文件）就近取。
pub(crate) fn bar_levels(levels: &[f32], bars: usize) -> Vec<f32> {
    if levels.is_empty() || bars == 0 {
        return vec![0.0; bars];
    }
    (0..bars)
        .map(|bar| {
            let start = bar * levels.len() / bars;
            let end = ((bar + 1) * levels.len() / bars)
                .max(start + 1)
                .min(levels.len());
            levels[start..end].iter().copied().fold(0.0, f32::max)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_take_the_loudest_slice_they_cover() {
        let levels = [0.1, 0.9, 0.2, 0.3, 0.4, 0.5];
        assert_eq!(bar_levels(&levels, 3), vec![0.9, 0.3, 0.5]);
        // 竖条比峰值多：每根取最近的一个，不越界。
        assert_eq!(bar_levels(&[0.5, 1.0], 4), vec![0.5, 0.5, 1.0, 1.0]);
        assert_eq!(bar_levels(&[], 2), vec![0.0, 0.0]);
    }
}
