//! 播完怎么办按钮的图标。

use bennu_theme::icons::IconSymbol;

use crate::preview_config::MediaEndAction;

/// 播完模式按钮的图标（音频、视频共用一个设置）：放完停（→|）、单个循环、接着放下一个。
pub(crate) fn end_action_icon(action: MediaEndAction) -> IconSymbol {
    match action {
        MediaEndAction::Stop => IconSymbol::StopAfterTrack,
        MediaEndAction::Repeat => IconSymbol::Repeat1,
        MediaEndAction::Next => IconSymbol::SkipForward,
    }
}
