//! 预览会话状态机：accept_preview 的内容分派与 clear_preview 的会话
//! 收尾，自 app-ui 的 app/preview_state.rs 迁入（impl FileBrowser →
//! impl PreviewEngine，逐字节保真；Task 输出统一为 PreviewMessage）。
//! 文件夹自动展开的层数是宿主的设置，由宿主转发层实时读取传入；全局
//! 错误通知的清除归宿主通知域，经验收结论回传。

use std::path::PathBuf;
use std::time::Duration;

use crate::task::Task;

use super::PreviewAcceptance;
use crate::commands::preview::{
    load_audio_cover_command, load_audio_lyrics_command, measure_audio_preview_duration_command,
};
use crate::picture::Picture;
use crate::preview::{ImagePreviewContent, PreviewContent, PreviewState, PreviewWindowProfile};
use crate::preview_message::PreviewMessage;

/// 预览换下来多久以后还空页：界面到下一帧、关窗口的动画走完才放手；一张张连着翻时等停下来只还一次。
const PAGE_RETURN_DELAY: Duration = Duration::from_secs(1);

impl super::PreviewEngine {
    pub fn accept_preview(
        &mut self,
        path: PathBuf,
        preview_outcome: Result<PreviewContent, String>,
        expand_levels: u8,
    ) -> (PreviewAcceptance, Task<PreviewMessage>) {
        let is_active_preview_request = matches!(
            &self.preview,
            Some(PreviewState::Loading(loading_path)) if loading_path == &path
        );
        if !is_active_preview_request {
            return (PreviewAcceptance::NotDisplayed, Task::none());
        }

        match preview_outcome {
            Ok(mut preview) => {
                let mut folder_command = Task::none();
                if let PreviewContent::Folder(folder) = &mut preview {
                    self.folder_preview_generation += 1;
                    folder_command = folder.begin(self.folder_preview_generation, expand_levels);
                }
                let command = match &preview {
                    PreviewContent::Text { path, opened } => {
                        self.clear_audio_preview();
                        self.audio_analysis = None;
                        self.clear_video_preview();
                        self.open_text_document(path.clone(), opened)
                    }
                    PreviewContent::Audio { path, details, .. } => {
                        self.text_preview_document = None;
                        self.clear_video_preview();
                        // 打开播放在这里而不在宿主分派处：只有声音的「视频」走视频分派，
                        // 内容到了才知道是音频。
                        let open_playback = Task::batch([
                            self.ensure_preview_window_for_standalone_load(
                                PreviewWindowProfile::Audio,
                            ),
                            self.open_audio_preview(path.clone()),
                        ]);
                        self.begin_audio_analysis(path, details.len);
                        let measure_duration = if details.probe.duration_is_estimate {
                            measure_audio_preview_duration_command(path.clone())
                        } else {
                            Task::none()
                        };
                        Task::batch([
                            open_playback,
                            measure_duration,
                            load_audio_cover_command(
                                path.clone(),
                                details.probe.embedded_cover_stream,
                            ),
                            if self.preview_load_surface.shows_media_extras() {
                                load_audio_lyrics_command(
                                    path.clone(),
                                    details.probe.embedded_lyrics.clone(),
                                )
                            } else {
                                Task::none()
                            },
                        ])
                    }
                    PreviewContent::Video { path, details, .. } => {
                        self.text_preview_document = None;
                        self.clear_audio_preview();
                        self.audio_analysis = None;
                        self.open_video_preview(path, details)
                    }
                    PreviewContent::Sqlite(database) => {
                        self.text_preview_document = None;
                        self.clear_audio_preview();
                        self.audio_analysis = None;
                        self.clear_video_preview();
                        self.start_sqlite_preview(path.clone(), database)
                    }
                    _ => {
                        self.text_preview_document = None;
                        self.clear_audio_preview();
                        self.audio_analysis = None;
                        self.clear_video_preview();
                        Task::none()
                    }
                };
                self.preview = Some(PreviewState::Ready(preview));
                (
                    PreviewAcceptance::ContentReady,
                    Task::batch([command, folder_command]),
                )
            }
            Err(error) => {
                self.text_preview_document = None;
                self.clear_audio_preview();
                self.audio_analysis = None;
                self.clear_video_preview();
                self.preview = Some(PreviewState::Error(error));
                // 面板会话不弹独立窗口;错误态直接呈现在面板里。
                // 不可达兜底：standalone 会话 start 时已开窗，面板会话被
                // surface 守卫拦截；档位取 Regular 与错误面板呈现一致。
                (
                    PreviewAcceptance::NotDisplayed,
                    self.ensure_preview_window_for_standalone_load(PreviewWindowProfile::Regular),
                )
            }
        }
    }

    pub fn clear_preview(&mut self) {
        // 固定生效期间，主窗口的点击/框选等交互不得清空预览内容。
        // 打开预览的流程总是先经 close_preview_window（preview 已为 None），不受此守卫影响。
        if self.preview_window_pinned && self.preview_window.is_some() && self.preview.is_some() {
            return;
        }
        self.invalidate_animated_image_preview();
        self.invalidate_original_image_preview();
        self.loading_backdrop = None;
        // 丢掉句柄就停掉还在跑的加载（压缩包列目录、读音视频信息……），子进程随之结束。
        self.preview_load = None;
        self.cancel_document_preview();
        self.cancel_remote_preview_download();
        self.text_preview_document = None;
        self.clear_sqlite_preview();
        self.clear_audio_preview();
        self.audio_analysis = None;
        self.clear_video_preview();
        let Some(preview) = self.preview.take() else {
            return;
        };
        if let PreviewState::Ready(PreviewContent::Image(ImagePreviewContent::OriginalRaster {
            raster_handle,
            placeholder_handle,
            ..
        })) = preview
        {
            Self::release_original_raster_handles(raster_handle, placeholder_handle);
        }
        self.return_freed_pages_once_settled();
    }

    fn release_original_raster_handles(raster_handle: Picture, placeholder_handle: Picture) {
        let release = move || drop((raster_handle, placeholder_handle));
        // 原图 RGBA 缓冲区可能很大，不能让释放最后一个句柄阻塞 UI 更新线程。
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            // 释放属即发即弃：join 句柄仅命名以防 must_use，不等待完成
            let _release_join = runtime.spawn_blocking(release);
        } else {
            release();
        }
    }

    /// 预览关掉、换掉以后把空出来的堆页还给系统。glibc 自己只还堆顶那一段，翻过视频、小图、文档以后夹在中间的十几 MB 空页
    /// 一直算在程序头上。
    fn return_freed_pages_once_settled(&mut self) {
        if let Some(earlier) = self.page_return.take() {
            earlier.abort();
        }
        // 没有运行时的只有测试，进程跑完就没了。
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let page_return = runtime.spawn(async {
                tokio::time::sleep(PAGE_RETURN_DELAY).await;
                // 整理时占着堆的锁，不占运行时的线程。
                tokio::task::spawn_blocking(|| {
                    #[cfg(all(target_os = "linux", target_env = "gnu"))]
                    let _ = unsafe { libc::malloc_trim(0) };
                })
                .await
                .expect("还空页不会崩");
            });
            self.page_return = Some(page_return.abort_handle());
        }
    }
}
