//! 音视频/动图预览共用的底部控制件词汇：共享尺寸常量、迷你进度条
//! （交叉淡化契约见 image-preview-guidelines 第三节）、淡出滑杆/图标
//! 样式与播放位置文案。自 app-ui view/preview_panel.rs 下沉，逐字节保真。
//! 另有字幕、音轨、倍速共用的往上弹选择菜单和倍速按钮。

use bennu_theme::icons::IconSymbol;

use crate::preview_config::MediaEndAction;

pub(crate) const VIDEO_PREVIEW_CONTROL_HEIGHT: f32 = 88.0;

/// 播完模式按钮的图标（音频、视频共用一个设置）：放完停（→|）、单个循环、接着放下一个。
pub(crate) fn end_action_icon(action: MediaEndAction) -> IconSymbol {
    match action {
        MediaEndAction::Stop => IconSymbol::StopAfterTrack,
        MediaEndAction::Repeat => IconSymbol::Repeat1,
        MediaEndAction::Next => IconSymbol::SkipForward,
    }
}

#[cfg(test)]
mod tests {

}
