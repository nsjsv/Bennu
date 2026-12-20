//! 视频预览面板（帧视图/底部控件/音量/迷你进度条）。自 app-ui
//! view/preview_panel.rs 下沉，逐字节保真；控件透明度契约见
//! image-preview-guidelines 第三节。

use crate::preview_config::MediaEndAction;
use bennu_localization::tr;

/// 播完怎么办（和音频共用一个设置）：图标 + 小字，三种模式的图标不常见，光看图标认不出。
/// 视频的说法是「单个循环 / 播下一个」；侧边面板的播完按钮拿它当提示。
pub(crate) fn video_end_action_label(action: MediaEndAction) -> String {
    match action {
        MediaEndAction::Stop => tr!("Stop After Video"),
        MediaEndAction::Repeat => tr!("Repeat Video"),
        MediaEndAction::Next => tr!("Play Next Video"),
    }
}

#[cfg(test)]
mod tests {

}
