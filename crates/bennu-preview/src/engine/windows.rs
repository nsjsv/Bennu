//! 预览窗口机械：窗口设置、尺寸档位常量与开/关/适配状态机，自 app-ui
//! 的 app/windows.rs 预览分支迁入（iced window Task 与宿主无关，任务
//! design.md「窗口命令由引擎直接产出」）。宿主侧窗口管理（焦点簿记、
//! 最大化观测、滚动条视口回收、Escape 路由）留在宿主转发层。

use std::path::{Path, PathBuf};

use crate::task::{
    preview_window, PreviewRequest, PreviewWindowRequest, PreviewWindowSettings, Task,
};
use crate::window_shell::HEADER_BAR_HEIGHT;
use iced::window::{self, Id};
use iced::Size;

use super::PreviewEngine;
use crate::commands::preview::measure_preview_display_command;
use crate::preview::{
    DisplayMetrics, ImagePreviewContent, PreviewContent, PreviewSize, PreviewState,
    PreviewWindowProfile, PREVIEW_WINDOW_INITIAL_CONTROLS_DURATION,
};
use crate::preview_message::PreviewMessage;

const DEFAULT_PREVIEW_WIDTH: f32 = 720.0;
const DEFAULT_PREVIEW_HEIGHT: f32 = 900.0;
const MIN_PREVIEW_WIDTH: f32 = 420.0;
const MIN_PREVIEW_HEIGHT: f32 = 260.0;
const DEFAULT_IMAGE_PREVIEW_WIDTH: f32 = 748.0;
const DEFAULT_IMAGE_PREVIEW_HEIGHT: f32 = 636.0;
const MIN_IMAGE_PREVIEW_WIDTH: f32 = 360.0;
const MIN_IMAGE_PREVIEW_HEIGHT: f32 = 260.0;
const IMAGE_PREVIEW_INITIAL_FIT_MAX_WIDTH: f32 = 1080.0;
const IMAGE_PREVIEW_INITIAL_FIT_MAX_HEIGHT: f32 = 940.0;
// 默认够左右分栏（封面 + 信息，下面进度与控件）；最小时上下排仍放得下信息与控件。
const DEFAULT_AUDIO_PREVIEW_WIDTH: f32 = 760.0;
const DEFAULT_AUDIO_PREVIEW_HEIGHT: f32 = 360.0;
const MIN_AUDIO_PREVIEW_WIDTH: f32 = 420.0;
const MIN_AUDIO_PREVIEW_HEIGHT: f32 = 260.0;
const DEFAULT_VIDEO_PREVIEW_WIDTH: f32 = 748.0;
const DEFAULT_VIDEO_PREVIEW_HEIGHT: f32 = 501.0;
const MIN_VIDEO_PREVIEW_WIDTH: f32 = 360.0;
const MIN_VIDEO_PREVIEW_HEIGHT: f32 = 320.0;
const VIDEO_PREVIEW_INITIAL_FIT_MAX_WIDTH: f32 = 1080.0;
const VIDEO_PREVIEW_INITIAL_FIT_MAX_HEIGHT: f32 = 940.0;
const PREVIEW_RESIZE_MATCH_TOLERANCE: f32 = 1.0;
// 窗口最多占屏幕的这么多（宽、高各自算）。Wayland 客户端拿不到面板占掉的工作区，合成器把悬浮窗放在
// 工作区中间：留一成给面板和四周边距，窗口边框才不会顶到屏幕边上被切掉。
const PREVIEW_SCREEN_SHARE: f32 = 0.9;

/// 预览窗口的宿主进程身份：开窗 Settings 需要 app id 与图标，二者是
/// 宿主进程属性（app-ui 与 portal 各自不同），由宿主构造引擎时注入。
#[derive(Debug, Clone)]
pub struct PreviewWindowIdentity {
    pub app_id: String,
    pub icon: Option<window::Icon>,
}

pub fn preview_window_settings(
    profile: PreviewWindowProfile,
    size: PreviewSize,
    identity: &PreviewWindowIdentity,
) -> window::Settings {
    let size = clamp_preview_size_to_minimum(profile, size);
    let min_size = preview_min_size(profile);
    let mut settings = window::Settings {
        size: preview_window_size_for_content(size),
        min_size: Some(preview_window_size_for_content(PreviewSize {
            width: min_size.width,
            height: min_size.height,
        })),
        decorations: false,
        exit_on_close_request: true,
        ..window::Settings::default()
    };
    settings.platform_specific.application_id = identity.app_id.clone();
    settings.icon = identity.icon.clone();
    settings
}

/// 预览窗口 = 常驻顶栏 + 下面的内容区；`PreviewSize` 只指内容区，按图片 / 视频比例
/// 算出的尺寸因此不会被顶栏挤歪。
pub fn preview_window_size_for_content(content_size: PreviewSize) -> Size {
    Size::new(content_size.width, content_size.height + HEADER_BAR_HEIGHT)
}

pub fn preview_content_size_from_window(
    profile: PreviewWindowProfile,
    width: f32,
    height: f32,
) -> PreviewSize {
    clamp_preview_size_to_minimum(
        profile,
        PreviewSize {
            width,
            height: height - HEADER_BAR_HEIGHT,
        },
    )
}

pub fn default_preview_size(profile: PreviewWindowProfile) -> PreviewSize {
    match profile {
        PreviewWindowProfile::Regular => PreviewSize {
            width: DEFAULT_PREVIEW_WIDTH,
            height: DEFAULT_PREVIEW_HEIGHT,
        },
        PreviewWindowProfile::Image => PreviewSize {
            width: DEFAULT_IMAGE_PREVIEW_WIDTH,
            height: DEFAULT_IMAGE_PREVIEW_HEIGHT,
        },
        PreviewWindowProfile::Audio => PreviewSize {
            width: DEFAULT_AUDIO_PREVIEW_WIDTH,
            height: DEFAULT_AUDIO_PREVIEW_HEIGHT,
        },
        PreviewWindowProfile::Video => PreviewSize {
            width: DEFAULT_VIDEO_PREVIEW_WIDTH,
            height: DEFAULT_VIDEO_PREVIEW_HEIGHT,
        },
    }
}

pub fn clamp_preview_size_to_minimum(
    profile: PreviewWindowProfile,
    size: PreviewSize,
) -> PreviewSize {
    let min_size = preview_min_size(profile);
    PreviewSize {
        width: size.width.max(min_size.width),
        height: size.height.max(min_size.height),
    }
}

/// 请求的内容区尺寸按屏幕收住：窗口（内容区 + 顶栏）不超出屏幕的 [`PREVIEW_SCREEN_SHARE`]。图片、视频等比缩，
/// 文档、音频宽高各自收；屏幕还没量到就原样返回。只收不放，最小尺寸由调用方随后保证（屏幕再小也不小于最小）。
pub fn fit_preview_size_to_screen(
    profile: PreviewWindowProfile,
    size: PreviewSize,
    display: Option<DisplayMetrics>,
) -> PreviewSize {
    let Some(display) = display else {
        return size;
    };
    let screen = display.logical_size();
    let max_width = screen.width * PREVIEW_SCREEN_SHARE;
    let max_height = screen.height * PREVIEW_SCREEN_SHARE - HEADER_BAR_HEIGHT;
    if profile.keeps_media_aspect() {
        let scale = (max_width / size.width)
            .min(max_height / size.height)
            .min(1.0);
        PreviewSize {
            width: size.width * scale,
            height: size.height * scale,
        }
    } else {
        PreviewSize {
            width: size.width.min(max_width),
            height: size.height.min(max_height),
        }
    }
}

pub fn preview_min_size(profile: PreviewWindowProfile) -> Size {
    match profile {
        PreviewWindowProfile::Regular => Size::new(MIN_PREVIEW_WIDTH, MIN_PREVIEW_HEIGHT),
        PreviewWindowProfile::Image => Size::new(MIN_IMAGE_PREVIEW_WIDTH, MIN_IMAGE_PREVIEW_HEIGHT),
        PreviewWindowProfile::Audio => Size::new(MIN_AUDIO_PREVIEW_WIDTH, MIN_AUDIO_PREVIEW_HEIGHT),
        PreviewWindowProfile::Video => Size::new(MIN_VIDEO_PREVIEW_WIDTH, MIN_VIDEO_PREVIEW_HEIGHT),
    }
}

pub fn image_preview_initial_fit_max_size() -> Size {
    Size::new(
        IMAGE_PREVIEW_INITIAL_FIT_MAX_WIDTH,
        IMAGE_PREVIEW_INITIAL_FIT_MAX_HEIGHT,
    )
}

pub fn video_preview_initial_fit_max_size() -> Size {
    Size::new(
        VIDEO_PREVIEW_INITIAL_FIT_MAX_WIDTH,
        VIDEO_PREVIEW_INITIAL_FIT_MAX_HEIGHT,
    )
}

pub fn image_preview_size_from_dimensions(width: u32, height: u32) -> PreviewSize {
    let max_size = image_preview_initial_fit_max_size();
    let image_width = width as f32;
    let image_height = height as f32;
    let scale = (max_size.width / image_width)
        .min(max_size.height / image_height)
        .min(1.0);

    PreviewSize {
        width: image_width * scale,
        height: image_height * scale,
    }
}

pub fn animated_image_preview_size_from_dimensions(width: u32, height: u32) -> PreviewSize {
    let min_size = preview_min_size(PreviewWindowProfile::Image);
    let image_width = width as f32;
    let image_height = height as f32;
    let scale_to_maximum = (IMAGE_PREVIEW_INITIAL_FIT_MAX_WIDTH / image_width)
        .min(IMAGE_PREVIEW_INITIAL_FIT_MAX_HEIGHT / image_height);
    let scale_to_minimum = (min_size.width / image_width).max(min_size.height / image_height);
    if scale_to_minimum > scale_to_maximum {
        return PreviewSize {
            width: min_size.width,
            height: min_size.height,
        };
    }

    let scale = scale_to_minimum.max(scale_to_maximum.min(1.0));
    PreviewSize {
        width: image_width * scale,
        height: image_height * scale,
    }
}

pub fn video_preview_size_from_frame(width: u32, height: u32) -> PreviewSize {
    let max_size = video_preview_initial_fit_max_size();
    let frame_width = width as f32;
    let frame_height = height as f32;
    let scale = (max_size.width / frame_width)
        .min(max_size.height / frame_height)
        .min(1.0);

    PreviewSize {
        width: frame_width * scale,
        height: frame_height * scale,
    }
}

pub fn preview_size_matches(actual: PreviewSize, expected: PreviewSize) -> bool {
    (actual.width - expected.width).abs() <= PREVIEW_RESIZE_MATCH_TOLERANCE
        && (actual.height - expected.height).abs() <= PREVIEW_RESIZE_MATCH_TOLERANCE
}

fn preview_window_initial_controls_command(generation: u64) -> Task<PreviewMessage> {
    Task::perform(
        async move {
            tokio::time::sleep(PREVIEW_WINDOW_INITIAL_CONTROLS_DURATION).await;
            generation
        },
        PreviewMessage::PreviewWindowInitialControlsElapsed,
    )
}

impl PreviewEngine {
    /// 呈现/聚焦预览窗口，这一档按默认尺寸。宿主焦点簿记不归引擎所有，窗口呈现时随任务
    /// 发出 [`PreviewMessage::PreviewWindowPresented`]，由宿主的消息处理者认领。
    pub fn ensure_preview_window(
        &mut self,
        profile: PreviewWindowProfile,
    ) -> (Id, Task<PreviewMessage>) {
        self.update_preview_window(profile, default_preview_size(profile))
    }

    pub fn toggle_preview_window_pin(&mut self) -> Task<PreviewMessage> {
        self.preview_window_pinned = !self.preview_window_pinned;
        Task::none()
    }

    pub fn open_image_preview_window_for_dimensions(
        &mut self,
        width: u32,
        height: u32,
    ) -> Task<PreviewMessage> {
        if width == 0 || height == 0 {
            return self.open_image_preview_error_window();
        }
        self.update_preview_window(
            PreviewWindowProfile::Image,
            image_preview_size_from_dimensions(width, height),
        )
        .1
    }

    pub fn open_animated_image_preview_window_for_dimensions(
        &mut self,
        width: u32,
        height: u32,
    ) -> Task<PreviewMessage> {
        self.update_preview_window(
            PreviewWindowProfile::Image,
            animated_image_preview_size_from_dimensions(width, height),
        )
        .1
    }

    pub fn open_image_preview_window_with_default_size(&mut self) -> Task<PreviewMessage> {
        self.update_preview_window(
            PreviewWindowProfile::Image,
            default_preview_size(PreviewWindowProfile::Image),
        )
        .1
    }

    pub fn open_image_preview_error_window(&mut self) -> Task<PreviewMessage> {
        self.open_image_preview_window_with_default_size()
    }

    /// 按这一档、这个内容区尺寸呈现预览窗口：已开着就原地改档、改大小并聚焦，没开就新开。尺寸先按屏幕
    /// 收住；每次呈现都重新量一下屏幕，量到的和记着的不一样（第一次、换了屏幕）时 accept_preview_display
    /// 再按同一条规则收一遍。
    fn update_preview_window(
        &mut self,
        profile: PreviewWindowProfile,
        size: PreviewSize,
    ) -> (Id, Task<PreviewMessage>) {
        self.preview_window_profile = profile;
        self.preview_size = self.preview_window_content_size(profile, size);
        self.pending_preview_resize = Some(self.preview_size);

        let (window, place) = match self.preview_window {
            Some(window) => {
                let min_size = preview_min_size(profile);
                let resize = preview_window(
                    window,
                    PreviewWindowRequest::SetMinContentSize(PreviewSize {
                        width: min_size.width,
                        height: min_size.height,
                    }),
                )
                .chain(preview_window(
                    window,
                    PreviewWindowRequest::ResizeContent(self.preview_size),
                ));
                (
                    window,
                    Task::batch([
                        resize,
                        preview_window(window, PreviewWindowRequest::GainFocus),
                    ]),
                )
            }
            None => {
                self.preview_window_pointer_y = None;
                let (window, command) = self.open_preview_window(profile, self.preview_size);
                self.preview_window = Some(window);
                (window, command)
            }
        };
        // 新开窗口时上面先清了指针位置：底部控件按新窗口重算，不沿用旧窗口的指针。
        self.reset_preview_window_bottom_controls();
        let initial_controls = self.start_preview_window_initial_controls();
        (
            window,
            Task::batch([
                place,
                initial_controls,
                measure_preview_display_command(),
                Task::done(PreviewMessage::PreviewWindowPresented(window)),
            ]),
        )
    }

    /// 这一档请求的内容区尺寸落到窗口上：按已知屏幕收住，再保证不小于这一档的最小尺寸。
    fn preview_window_content_size(
        &self,
        profile: PreviewWindowProfile,
        size: PreviewSize,
    ) -> PreviewSize {
        clamp_preview_size_to_minimum(
            profile,
            fit_preview_size_to_screen(profile, size, self.display),
        )
    }

    /// 屏幕刚量到：开着的独立窗口按新屏幕再收一遍，超出了就原地缩回来；没变就什么都不发。
    pub(super) fn refit_preview_window_to_screen(&mut self) -> Task<PreviewMessage> {
        let Some(window) = self.preview_window else {
            return Task::none();
        };
        let fitted =
            self.preview_window_content_size(self.preview_window_profile, self.preview_size);
        if preview_size_matches(fitted, self.preview_size) {
            return Task::none();
        }
        self.preview_size = fitted;
        self.pending_preview_resize = Some(fitted);
        preview_window(window, PreviewWindowRequest::ResizeContent(fitted))
    }

    pub(super) fn preview_window_has_bottom_media_controls(&self) -> bool {
        match self.preview.as_ref() {
            Some(PreviewState::Ready(PreviewContent::Video { .. })) => true,
            // 缩略图占位时还不知道原图多大，缩放控件等原图到了才有。
            Some(PreviewState::Ready(PreviewContent::Image(content))) => {
                !matches!(content, ImagePreviewContent::Thumbnail { .. })
            }
            Some(PreviewState::Ready(PreviewContent::AnimatedImage(preview))) => {
                preview.playback_duration().is_some()
            }
            _ => false,
        }
    }

    fn reset_preview_window_bottom_controls(&mut self) {
        self.preview_window_bottom_controls.reset_hidden();
        self.refresh_preview_window_bottom_controls();
    }

    pub fn refresh_preview_window_bottom_controls(&mut self) {
        // 全屏时控件按「鼠标动没动」显隐（video_fullscreen），不按指针在不在底部。
        if self.video_fullscreen.is_some() {
            return;
        }
        if !self.preview_window_has_bottom_media_controls() {
            self.preview_window_bottom_controls.reset_hidden();
            return;
        }

        // 指针 y 是窗口坐标；底部控制条贴着内容区底边，换算到内容区坐标。
        if let Some(pointer_y) = self.preview_window_pointer_y {
            let panel_height = self.preview_size.height;
            self.preview_window_bottom_controls
                .update_for_bottom_cursor_y(pointer_y - HEADER_BAR_HEIGHT, panel_height);
        }
    }

    pub fn fit_preview_window_to_video_frame(
        &mut self,
        width: u32,
        height: u32,
    ) -> Task<PreviewMessage> {
        if width == 0 || height == 0 {
            return Task::none();
        }

        self.update_preview_window(
            PreviewWindowProfile::Video,
            video_preview_size_from_frame(width, height),
        )
        .1
    }

    /// 刚打开时把视频底部控制条亮一会儿，再自动淡出。
    pub fn start_preview_window_initial_controls(&mut self) -> Task<PreviewMessage> {
        self.cancel_preview_window_initial_controls_hide();
        if !self.preview_window_has_bottom_media_controls() {
            self.preview_window_bottom_controls.reset_hidden();
            return Task::none();
        }
        self.preview_window_bottom_controls.start_reveal();
        preview_window_initial_controls_command(self.preview_window_initial_controls_generation)
    }

    pub fn cancel_preview_window_initial_controls_hide(&mut self) {
        self.preview_window_initial_controls_generation = self
            .preview_window_initial_controls_generation
            .wrapping_add(1);
    }

    pub fn hide_preview_window_initial_controls(&mut self, generation: u64) {
        if generation != self.preview_window_initial_controls_generation {
            return;
        }
        if !self.preview_window_has_bottom_media_controls() {
            self.preview_window_bottom_controls.reset_hidden();
        } else if self.preview_window_pointer_y.is_some() {
            self.refresh_preview_window_bottom_controls();
        } else {
            self.preview_window_bottom_controls.start_hide();
        }
    }

    /// 关闭预览窗口会话：复位固定/清理内容/复位 chrome 后取走窗口。
    /// 返回被关闭的窗口 id（None = 本就没有窗口，状态复位照常执行），
    /// 宿主用它完成焦点与滚动条视口的收尾。
    pub fn close_preview_window(&mut self) -> (Option<Id>, Task<PreviewMessage>) {
        // 先复位固定，保证 clear_preview 的固定守卫不会跳过内容清理。
        self.preview_window_pinned = false;
        self.preview_shown_path = None;
        self.clear_preview();
        self.dismiss_preview_window()
    }

    /// 窗口自己的状态复位（固定、信息层、窗口全屏、底部控件），取走窗口；内容归调用方处理。
    pub(super) fn dismiss_preview_window(&mut self) -> (Option<Id>, Task<PreviewMessage>) {
        self.preview_window_pinned = false;
        self.image_info_visible = false;
        if self.video_fullscreen == Some(super::video_fullscreen::VideoFullscreen::PreviewWindow) {
            self.video_fullscreen = None;
            self.fullscreen_idle = super::video_fullscreen::FullscreenIdle::default();
        }
        self.pending_preview_resize = None;
        self.preview_window_pointer_y = None;
        self.cancel_preview_window_initial_controls_hide();
        self.preview_window_bottom_controls.reset_hidden();
        let Some(window) = self.preview_window.take() else {
            return (None, Task::none());
        };
        (
            Some(window),
            preview_window(window, PreviewWindowRequest::Close),
        )
    }

    /// 新开预览窗口，挂在主人窗口下面。全屏着「播下一个」时新窗口直接以全屏打开（开好再切会和
    /// 开窗赛跑）。
    fn open_preview_window(
        &self,
        profile: PreviewWindowProfile,
        size: PreviewSize,
    ) -> (Id, Task<PreviewMessage>) {
        let window = Id::unique();
        let open = Task::request(PreviewRequest::OpenWindow {
            window,
            owner: self.owner_window,
            settings: PreviewWindowSettings {
                profile,
                size,
                fullscreen: self.video_fullscreen
                    == Some(super::video_fullscreen::VideoFullscreen::PreviewWindow),
                identity: self.window_identity.clone(),
            },
        });
        (window, open)
    }

    /// 宿主收到窗口拿到焦点时告诉引擎。
    pub fn note_window_focused(&mut self, window: Id) {
        if self.preview_window == Some(window) {
            self.preview_window_focused = Some(window);
        }
    }

    /// 失焦自动关闭的判定：预览窗口拿到过焦点、现在失焦且未被钉住时按 Space 语义关闭。X11 上新开的窗口
    /// 在拿到焦点之前会先收到一次失焦，那一次不算，不然预览窗一开就关。
    pub fn should_close_unfocused_window(&self, window: Id) -> bool {
        self.preview_window == Some(window)
            && self.preview_window_focused == Some(window)
            && !self.preview_window_pinned
    }

    /// 加载管线中的窗口呈现步骤：独立窗口会话照常确保/聚焦窗口，
    /// 面板会话原样跳过，窗口保持关闭、不缩放、不抢焦点。
    pub fn preview_window_presentation_command(
        &mut self,
        profile: PreviewWindowProfile,
    ) -> Task<PreviewMessage> {
        match self.preview_load_surface {
            super::PreviewLoadSurface::StandaloneWindow => self.ensure_preview_window(profile).1,
            super::PreviewLoadSurface::RightDockedPanel => Task::none(),
        }
    }

    /// 图片、视频的独立窗口按画面比例开，要等读出尺寸。读得慢时（冷盘上第一次看视频，光把 ffmpeg
    /// 的库读进来就要好几秒）不能一直没有窗口、看着像卡住了：到点还在等就按这一档的默认大小先开，
    /// 里面是加载中；尺寸到了视频按比例调，图片窗口留着这个大小。读得快时窗口照旧一次按比例开好。
    pub fn preview_window_deadline_command(
        &self,
        path: PathBuf,
        profile: PreviewWindowProfile,
    ) -> Task<PreviewMessage> {
        if self.preview_load_surface != super::PreviewLoadSurface::StandaloneWindow
            || self.preview_window.is_some()
        {
            return Task::none();
        }
        Task::perform(
            async move {
                tokio::time::sleep(crate::preview_reveal::LOADING_HINT_DELAY).await;
                path
            },
            move |path| PreviewMessage::PreviewWindowDeadlineReached(path, profile),
        )
    }

    pub(super) fn accept_preview_window_deadline(
        &mut self,
        path: &Path,
        profile: PreviewWindowProfile,
    ) -> Task<PreviewMessage> {
        if !matches!(&self.preview, Some(PreviewState::Loading(loading)) if loading == path) {
            return Task::none();
        }
        self.ensure_preview_window_for_standalone_load(profile)
    }

    /// 与 [`Self::preview_window_presentation_command`] 同一边界的异步回流
    /// 形态：窗口缺失时补开，仅对独立窗口会话生效。
    pub fn ensure_preview_window_for_standalone_load(
        &mut self,
        profile: PreviewWindowProfile,
    ) -> Task<PreviewMessage> {
        if self.preview_load_surface == super::PreviewLoadSurface::StandaloneWindow
            && self.preview_window.is_none()
        {
            return self.ensure_preview_window(profile).1;
        }
        Task::none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview::PREVIEW_WINDOW_INITIAL_CONTROLS_DURATION;
    use iced::futures::StreamExt;

    #[tokio::test]
    async fn preview_window_initial_controls_command_waits_for_configured_duration() {
        let mut task = iced_runtime::task::into_stream(crate::task::into_iced(preview_window_initial_controls_command(7)))
            .expect("initial controls task stream");
        assert!(
            tokio::time::timeout(PREVIEW_WINDOW_INITIAL_CONTROLS_DURATION / 2, task.next())
                .await
                .is_err()
        );
        let message = tokio::time::timeout(
            PREVIEW_WINDOW_INITIAL_CONTROLS_DURATION + std::time::Duration::from_millis(100),
            task.next(),
        )
        .await
        .expect("initial controls timer timed out")
        .expect("initial controls task ended");
        assert!(matches!(
            message,
            iced_runtime::Action::Output(PreviewMessage::PreviewWindowInitialControlsElapsed(7))
        ));
    }

    /// 这件活里马上就要宿主做的事（等着计时、等着回话的不算）。
    fn requests_now(task: Task<PreviewMessage>) -> Vec<PreviewRequest> {
        use futures::FutureExt;
        let Some(mut stream) = task.into_stream() else {
            return Vec::new();
        };
        let mut requests = Vec::new();
        while let Some(Some(action)) = stream.next().now_or_never() {
            if let crate::task::Action::Request(request) = action {
                requests.push(request);
            }
        }
        requests
    }

    /// 开窗、关窗都是交给宿主的请求，说的是引擎记着的那个窗口。
    #[test]
    fn the_host_opens_and_closes_the_window_the_engine_remembers() {
        use super::super::test_support::test_engine;
        use super::super::PreviewLoadSurface;

        let mut engine = test_engine(PreviewLoadSurface::StandaloneWindow);
        let (window, open) = engine.ensure_preview_window(PreviewWindowProfile::Video);
        assert_eq!(engine.preview_window, Some(window));
        let opened = requests_now(open).into_iter().any(|request| {
            matches!(request, PreviewRequest::OpenWindow { window: opened, settings, .. }
                if opened == window && settings.profile == PreviewWindowProfile::Video)
        });
        assert!(opened, "要宿主开这个窗口");

        let (closed, close) = engine.dismiss_preview_window();
        assert_eq!(closed, Some(window));
        assert!(matches!(
            requests_now(close).as_slice(),
            [PreviewRequest::Window { window: asked, request: PreviewWindowRequest::Close }]
                if *asked == window
        ));
    }

    #[test]
    fn a_slow_size_read_opens_the_window_at_the_deadline() {
        use super::super::test_support::test_engine;
        use super::super::PreviewLoadSurface;

        let mut engine = test_engine(PreviewLoadSurface::StandaloneWindow);
        let clip = PathBuf::from("/p/clip.mp4");
        engine.preview = Some(PreviewState::Loading(clip.clone()));
        let deadline =
            engine.preview_window_deadline_command(clip.clone(), PreviewWindowProfile::Video);
        assert!(deadline.units() > 0);
        // 到点还在读：按视频这一档的默认大小先开，里面是加载中。
        let _ = engine.accept_preview_window_deadline(&clip, PreviewWindowProfile::Video);
        assert!(engine.preview_window.is_some());
        assert_eq!(engine.preview_window_profile, PreviewWindowProfile::Video);
        // 窗口开着了：后面的会话（在窗口里换文件）不再计时。
        let next = engine.preview_window_deadline_command(clip, PreviewWindowProfile::Video);
        assert_eq!(next.units(), 0);

        // 图片窗口先按默认大小开了，尺寸到了不再改大小（用户这时可能已经在拖它）。
        let mut engine = test_engine(PreviewLoadSurface::StandaloneWindow);
        let photo = PathBuf::from("/p/photo.jpg");
        engine.show_image_loading(photo.clone());
        let _ = engine.accept_preview_window_deadline(&photo, PreviewWindowProfile::Image);
        assert_eq!(engine.preview_window_profile, PreviewWindowProfile::Image);
        assert_eq!(
            engine.fit_image_preview_window(Some((4000, 3000))).units(),
            0
        );
    }

    // 1080p 屏开 125%：逻辑 1536×864，比文档窗口默认的 948 高还矮。
    const FULL_HD_AT_125: DisplayMetrics = DisplayMetrics {
        pixels: iced::Size::new(1920, 1080),
        scale_factor: 1.25,
    };

    fn window_height(size: PreviewSize) -> f32 {
        preview_window_size_for_content(size).height
    }

    #[test]
    fn a_document_window_stays_inside_a_short_screen() {
        let requested = default_preview_size(PreviewWindowProfile::Regular);
        let fitted = fit_preview_size_to_screen(
            PreviewWindowProfile::Regular,
            requested,
            Some(FULL_HD_AT_125),
        );
        assert!(window_height(fitted) <= 864.0 * PREVIEW_SCREEN_SHARE + 0.01);
        // 文档没有画面比例：只收高度，宽度原样。
        assert_eq!(fitted.width, requested.width);

        // 宣传片录制时的屏幕（2560×1440 开 150%，逻辑 960 高）：上下都留出边。
        let recording = DisplayMetrics {
            pixels: iced::Size::new(2560, 1440),
            scale_factor: 1.5,
        };
        let fitted =
            fit_preview_size_to_screen(PreviewWindowProfile::Regular, requested, Some(recording));
        assert!(window_height(fitted) < 960.0 - 2.0 * 40.0);
    }

    #[test]
    fn a_portrait_photo_shrinks_without_changing_shape() {
        let requested = image_preview_size_from_dimensions(3000, 4000);
        let fitted = fit_preview_size_to_screen(
            PreviewWindowProfile::Image,
            requested,
            Some(FULL_HD_AT_125),
        );
        assert!(window_height(fitted) <= 864.0 * PREVIEW_SCREEN_SHARE + 0.01);
        assert!((fitted.width / fitted.height - 3.0 / 4.0).abs() < 0.001);
    }

    #[test]
    fn sizes_that_fit_and_unmeasured_screens_are_left_alone() {
        let small = PreviewSize {
            width: 600.0,
            height: 400.0,
        };
        for profile in [PreviewWindowProfile::Regular, PreviewWindowProfile::Video] {
            assert_eq!(
                fit_preview_size_to_screen(profile, small, Some(FULL_HD_AT_125)),
                small
            );
            let large = default_preview_size(PreviewWindowProfile::Regular);
            assert_eq!(fit_preview_size_to_screen(profile, large, None), large);
        }
    }

    #[test]
    fn on_a_tiny_screen_the_minimum_size_wins() {
        use super::super::test_support::test_engine;
        use super::super::PreviewLoadSurface;

        let mut engine = test_engine(PreviewLoadSurface::StandaloneWindow);
        engine.display = Some(DisplayMetrics {
            pixels: iced::Size::new(400, 300),
            scale_factor: 1.0,
        });
        let _ = engine.ensure_preview_window(PreviewWindowProfile::Regular);
        assert_eq!(engine.preview_size.height, MIN_PREVIEW_HEIGHT);
    }

    #[test]
    fn an_open_window_shrinks_once_the_screen_is_measured() {
        use super::super::test_support::test_engine;
        use super::super::PreviewLoadSurface;

        // 屏幕还没量到就开了窗（量屏幕和开窗赛跑）：先按默认大小开。
        let mut engine = test_engine(PreviewLoadSurface::StandaloneWindow);
        let _ = engine.ensure_preview_window(PreviewWindowProfile::Regular);
        assert_eq!(
            engine.preview_size,
            default_preview_size(PreviewWindowProfile::Regular)
        );

        // 量到了：开着的窗口原地收进屏幕，并记成程序发起的 resize。
        let refit = engine.accept_preview_display(Some(FULL_HD_AT_125));
        assert!(refit.units() > 0);
        assert!(window_height(engine.preview_size) <= 864.0 * PREVIEW_SCREEN_SHARE + 0.01);
        assert_eq!(engine.pending_preview_resize, Some(engine.preview_size));

        // 再量一次还是这块屏幕：已经放得下，不再发 resize。
        assert_eq!(
            engine.accept_preview_display(Some(FULL_HD_AT_125)).units(),
            0
        );

        // 侧边面板没有独立窗口，量到屏幕不动窗口。
        let mut panel = test_engine(PreviewLoadSurface::RightDockedPanel);
        assert_eq!(
            panel.accept_preview_display(Some(FULL_HD_AT_125)).units(),
            0
        );
    }

    #[test]
    fn the_deadline_leaves_finished_sessions_and_the_panel_alone() {
        use super::super::test_support::test_engine;
        use super::super::PreviewLoadSurface;

        let clip = PathBuf::from("/p/clip.mp4");
        let mut engine = test_engine(PreviewLoadSurface::StandaloneWindow);
        // 读得快：内容先到了，窗口已经按比例开过（这里没有窗口也不该补开）。
        engine.preview = Some(PreviewState::Error("broken".to_owned()));
        let _ = engine.accept_preview_window_deadline(&clip, PreviewWindowProfile::Video);
        assert!(engine.preview_window.is_none());
        // 已经关掉又换了别的文件：旧的到点不管新的。
        engine.preview = Some(PreviewState::Loading(PathBuf::from("/p/other.mp4")));
        let _ = engine.accept_preview_window_deadline(&clip, PreviewWindowProfile::Video);
        assert!(engine.preview_window.is_none());
        // 侧边面板的会话从不开窗。
        let panel = test_engine(PreviewLoadSurface::RightDockedPanel);
        let deadline = panel.preview_window_deadline_command(clip, PreviewWindowProfile::Video);
        assert_eq!(deadline.units(), 0);
    }
}
