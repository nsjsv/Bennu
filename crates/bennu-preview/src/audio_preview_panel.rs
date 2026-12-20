//! 音频预览面板。够宽时左右分栏（左封面 + 歌曲信息，歌词在右），不够宽时上下排；
//! 底部整宽是进度区、时间和控件。外面包一层媒体键盘壳（回车、方向键）。


use bennu_localization::tr;


use crate::audio_preview::AudioStreamFacts;
use crate::audio_track_text::{fact_line, stream_facts};
use crate::formatting::format_file_size;
use crate::preview::{
    AudioPreviewPlayback,
    AudioPreviewPlaybackStatus,
};
use crate::preview_config::MediaEndAction;

pub(crate) fn file_summary(stream: &AudioStreamFacts, len: u64) -> String {
    let mut facts = stream_facts(stream);
    facts.push(format_file_size(len));
    fact_line(facts)
}

/// 播放/暂停看按钮就知道；只有出错时多说一句。打开声音输出那一下（通常一两百毫秒）不写：
/// 多出一行再消失，整块会跳一下。
pub(crate) fn status_line(playback: &AudioPreviewPlayback) -> Option<String> {
    match playback.status {
        AudioPreviewPlaybackStatus::Error => Some(
            playback
                .error
                .as_ref()
                .map(|error| tr!("Audio unavailable: %1", error))
                .unwrap_or_else(|| tr!("Could not start audio preview")),
        ),
        _ => None,
    }
}

/// 按了播放、声音输出还在打开时按钮已经是暂停：不先变灰再变回来（闪一下）。这时再按，
/// 引擎不理（`toggle_audio_preview_playback`）。
pub(crate) fn audio_is_starting_or_playing(playback: &AudioPreviewPlayback) -> bool {
    matches!(
        playback.status,
        AudioPreviewPlaybackStatus::Loading | AudioPreviewPlaybackStatus::Playing
    )
}

/// 侧边面板的播完按钮只有图标，拿它当提示。
pub(crate) fn audio_end_action_label(action: MediaEndAction) -> String {
    match action {
        MediaEndAction::Stop => tr!("Stop After Track"),
        MediaEndAction::Repeat => tr!("Repeat Track"),
        MediaEndAction::Next => tr!("Play Next Track"),
    }
}

