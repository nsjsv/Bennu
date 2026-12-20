//! 预览子系统自有消息类型：两个宿主（app-ui / portal-backend）的顶层
//! Message 体系不同，共享状态机与命令层必须以本枚举为输出契约，宿主经
//! `Task::map` 包进各自 Message（iced 官方组合手段，见任务 design.md
//! 「PreviewMessage 独立枚举」）。只放两个宿主可能共有的预览消息；仅 app-ui
//! 设置窗口/停靠面板发出的输入域消息直接定义在 app-ui 的 Message 上。

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use bennu_ui_types::image;
use bennu_ui_types::window;

use crate::animated_image_preview::{AnimatedImageFrame, AnimatedImagePreview};
use crate::audio_preview::{AudioLyrics, AudioPreviewRuntime, AudioWaveform};
use crate::document_preview::DocumentPreviewMessage;
use crate::engine::PreviewLoadSurface;
use crate::image_preview_viewport::PreviewImageViewportMessage;
use crate::original_image_preview::{ImageProbe, ImageProbeError, OriginalImagePreview};
use crate::preview::{
    AudioTimelineView, PreviewContent, RemotePreviewCacheMessage, VideoPreviewFrame,
};
use crate::sqlite_preview::SqlitePreviewMessage;
use crate::text_document::{TextReadReply, TextViewerEvent};
use crate::text_preview::RenderedPreviewMode;

#[derive(Debug, Clone)]
pub enum PreviewMessage {
    PreviewLoaded(PathBuf, Result<PreviewContent, String>),
    /// 大小关量完了；继续往下加载要宿主分派（下载、按类型起加载），归宿主。
    FileSizeMeasured(crate::engine::FileSizeMeasured),
    DocumentPreview(DocumentPreviewMessage),
    SqlitePreview(SqlitePreviewMessage),
    RemotePreviewCache(RemotePreviewCacheMessage),
    AnimatedImagePreviewLoaded(PathBuf, u64, Result<AnimatedImagePreview, String>),
    OriginalImagePreviewLoaded(PathBuf, u64, Result<OriginalImagePreview, String>),
    /// 超大图放大后的切块：切完、块读回来。
    ZoomTiles(crate::zoom_tiles::ZoomTilesMessage),
    RetryImagePreview(PathBuf),
    FolderPreview(crate::folder_preview::FolderPreviewMessage),
    /// 文件夹预览里双击（或回车）了一项：打开它归宿主（主窗口进入文件夹、用默认程序
    /// 打开文件；对话框进入文件夹、选这个文件）。
    FolderEntryOpened {
        path: PathBuf,
        kind: file_core::FileKind,
    },
    /// 文本查看器的可见范围、跳转、超出窗口的复制。
    TextViewer(TextViewerEvent),
    /// 文本文档的后台读取回来了；`document` 不是当前文档就丢弃。
    TextRead {
        document: u64,
        reply: TextReadReply,
    },
    /// 预览中的文本文件可能变了（文件监视）。
    TextFileChanged {
        document: u64,
    },
    RenderedPreviewModeSelected(RenderedPreviewMode),
    /// 用户为当前文本预览指定编码；只对这次预览有效。
    TextPreviewEncodingSelected(&'static encoding_rs::Encoding),
    /// 状态栏的编码按钮：开或关编码菜单。
    TextEncodingMenuToggled,
    /// 在编码菜单外面按了鼠标：收起菜单。
    TextEncodingMenuDismissed,
    ImagePreviewDimensionsLoaded(PathBuf, u64, Result<ImageProbe, ImageProbeError>),
    /// ←/→：换到当前列表里的上一张/下一张图片（列表归宿主）。
    ImageStepRequested(ImageStep),
    /// 图片信息层开关（按钮、I 键）。
    ImageInfoToggled,
    ImageInfoLoaded(Arc<crate::preview::ImageInfo>),
    /// 屏幕量好了（量不到是 None）：图片按它定解多大、1:1 怎么算。
    PreviewDisplayMeasured(Option<crate::preview::DisplayMetrics>),
    /// 图片缩放平移，带着是哪个面上的（两个面各一份视口）。
    PreviewImageViewport(PreviewLoadSurface, PreviewImageViewportMessage),
    AnimatedImageFrameLoaded(AnimatedImageFrame),
    AnimatedImagePreviewFinished(PathBuf, u64),
    AnimatedImagePreviewFailed(PathBuf, u64, String),
    AnimatedImageSeekRequested(f32),
    AnimatedImageSeekCommitted,
    AudioPreviewPlaybackToggled,
    AudioPreviewStarted(PathBuf, Result<AudioPreviewRuntime, String>),
    /// 拖进度条途中：只改显示位置。
    AudioPreviewSeekRequested(f32),
    /// 松手（或键盘、点击这类一次到位的操作）：真正跳转。
    AudioPreviewSeekCommitted,
    /// ffprobe 只能估时长时，后台量出的准确时长。
    AudioPreviewDurationMeasured(PathBuf, Duration),
    AudioPreviewCoverLoaded(PathBuf, image::Handle),
    /// 「生成波形」按钮（网络挂载上的文件默认不算）。
    AudioWaveformRequested,
    AudioWaveformComputed(PathBuf, Result<Arc<AudioWaveform>, String>),
    AudioTimelineViewSelected(AudioTimelineView),
    AudioSpectrogramComputed(PathBuf, Result<image::Handle, String>),
    AudioLyricsLoaded(PathBuf, Arc<AudioLyrics>),
    /// 在带时间轴的歌词上滚滚轮：正数往后翻。
    AudioLyricsBrowsed(i32),
    /// 点了第几句（带时间轴的歌词），从这句开始放。
    AudioLyricsLineSelected(usize),
    CopyToolInstallCommand(file_core::ExternalTool),
    /// 播完模式按钮：交宿主按它提供的模式表轮换并记住。
    MediaEndActionCycled,
    /// 「播下一首」模式下这首放完了：宿主在当前列表里找下一首。
    /// 放完的那个和它是什么（音频接音频、视频接视频）。
    MediaNextRequested(PathBuf, crate::preview_loading::PreviewPathKind),
    AudioPreviewTick,
    VideoPreviewPlaybackToggled,
    VideoPreviewAudioStarted(PathBuf, u64, Result<AudioPreviewRuntime, String>),
    /// 屏幕多大（物理像素）；量不到是 None。量好才定出帧大小、开始解码。
    VideoPreviewDisplayMeasured(PathBuf, Option<bennu_ui_types::Size<u32>>),
    VideoPreviewSeekRequested(f32),
    VideoPreviewSeekCommitted,
    /// 音频、视频共用的音量（0.0–1.0）；交给宿主记住后再由 `set_media_volume` 生效。
    MediaVolumeChanged(f32),
    /// 倍速按钮：开关当前音频或视频的倍速菜单。
    MediaSpeedMenuToggled,
    /// 倍速菜单里选了一档。倍速只在这次运行里有效，引擎自己管，不交宿主。
    MediaSpeedSelected(crate::preview_config::PlaybackSpeed),
    /// 预览区聚焦时的播放快捷键，引擎分给当前的音频或视频。
    MediaKey(MediaKeyCommand),
    VideoPreviewTick,
    VideoPreviewFrameLoaded(VideoPreviewFrame),
    /// 单独解的一帧（右侧面板的静止画面、拖进度条时的关键帧）。
    VideoPreviewStillLoaded(VideoPreviewFrame),
    VideoPreviewStillFailed(PathBuf, u64, Duration, String),
    /// 指针第一次指到视频进度条上：开始做进度条缩略图（做过的不再做）。
    VideoStoryboardWanted,
    /// 进度条缩略图做好一格：哪个视频、第几格。
    VideoStoryboardCellLoaded(PathBuf, u32, bennu_ui_types::image::Handle),
    VideoPreviewMenuToggled(crate::preview::VideoMenu),
    /// 字幕菜单里选了第几条（`VideoPreviewDetails::subtitles`），None 是关掉。
    VideoPreviewSubtitleSelected(Option<usize>),
    VideoPreviewSubtitleReady(
        PathBuf,
        usize,
        Result<Arc<crate::video_preview::SubtitleBurn>, String>,
    ),
    /// 音轨菜单里选了第几条音轨（`-map 0:a:N`）。
    VideoPreviewAudioTrackSelected(usize),
    /// F 键、双击画面。
    VideoFullscreenToggled,
    /// 信息按钮、I 键。
    VideoPreviewInfoToggled,
    /// 全屏时「鼠标多久没动」的计时到了。
    VideoFullscreenIdleElapsed,
    /// 在画面上按了一下；单击还是双击由引擎等一会儿再定。
    VideoPreviewSurfacePressed,
    VideoPreviewClickSettled(u64),
    VideoPreviewFinished(PathBuf, u64),
    VideoPreviewFailed(PathBuf, u64, String),
    PreviewTreeDirectoryToggled(usize),
    /// 文件夹、压缩包树滚到哪了：只排看得见的行。
    PreviewTreeScrolled(crate::preview::TreeViewport),
    PreviewTreeAnimationTick,
    SqliteTablesResizeStarted,
    PreviewWindowPinToggled,
    /// 引擎呈现（开启或复用）预览窗口时随任务发出：宿主的焦点簿记
    /// （focused_window）不归引擎所有，由宿主认领。
    PreviewWindowPresented(window::Id),
    PreviewWindowInitialControlsElapsed(u64),
    /// 等尺寸才开的独立窗口（图片、视频）到点了：还在加载就先按默认大小开。
    PreviewWindowDeadlineReached(PathBuf, crate::preview::PreviewWindowProfile),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageStep {
    Previous,
    Next,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MediaKeyCommand {
    TogglePlayback,
    SeekForward(Duration),
    SeekBackward(Duration),
    /// 音量增减量（正数调大）。
    ChangeVolume(f32),
    /// [ 慢一档、] 快一档、Backspace 回到一倍速。
    SlowDown,
    SpeedUp,
    NormalSpeed,
    /// F：视频进出全屏（音频没有全屏，不处理）。
    ToggleFullscreen,
    /// I：视频信息层开关（音频不处理）。
    ToggleInfo,
}
