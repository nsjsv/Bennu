//! 预览内容回流：引擎不处理消息的宿主回退路由（From 散装分支的
//! 对齐物）、图片尺寸/原图/动图/文档/目录子级回流与首帧缩略图接线。
//! 生命周期/开关/窗口簿记在父模块（[`super`]），本模块只做内容态的
//! 接收与升级。

use bennu_preview::text_document::TextViewerEvent;
use std::path::PathBuf;

use file_core::{DirectoryEntry, FileKind};
use iced::window;
use iced::Task;

use bennu_preview::commands::preview::original_image_preview_command;
use bennu_preview::document_preview::DocumentPreviewMessage;
use bennu_preview::engine::{
    image_preview_size_from_dimensions, PendingPreviewThumbnailDisplay, SizeCheck,
};
use bennu_preview::original_image_preview::PreviewThumbnailStore;
use bennu_preview::original_image_preview::{ImageProbe, ImageProbeError};
use bennu_preview::preview::{ImagePreviewContent, PreviewContent, PreviewSize, PreviewState};
use bennu_preview::preview_message::PreviewMessage;
use thumbnails::{CachedThumbnail, ThumbnailRequest, ThumbnailSourceMetadata};

use crate::picker_session::thumbnails::ThumbnailLoadFailed;
use crate::picker_session::SessionMessage;
use crate::preview_scroll::{preview_scroll_id, PreviewScrollRegion};
use crate::thumbnail_dispatch::spawn_thumbnail_tasks;
use crate::{Message, PickerDaemon};

use super::PreviewHost;

/// 预览档位缩略图的最小/最大边长与升级阈值（主软件同值：512/1024/
/// 128；PREVIEW_THUMBNAIL_MAX_EDGE 主软件在 thumbnail_cache.rs）。
const PREVIEW_THUMBNAIL_MIN_EDGE: u32 = 512;
const PREVIEW_THUMBNAIL_MAX_EDGE: u32 = thumbnails::LARGEST_THUMBNAIL_EDGE;
const PREVIEW_RESIZE_EXTRA_PIXELS: u32 = 128;

/// Message::Preview 的 update 入口：引擎自足的变体由引擎处理，其余
/// 经 `Err` 还回后路由到宿主侧接收器；portal 无对应物的变体安全丢弃。
pub(crate) fn handle_preview_message(
    daemon: &mut PickerDaemon,
    message: PreviewMessage,
) -> Task<Message> {
    match message {
        // 尺寸探测回流需要会话缩略图体系（Task 已是 Message 域：含缩略
        // 图泵送），不经引擎。
        PreviewMessage::ImagePreviewDimensionsLoaded(path, generation, outcome) => {
            PreviewHost::accept_image_preview_dimensions(daemon, path, generation, outcome)
        }
        // 文件夹预览里双击：关掉预览窗，交给发起预览的那个选择窗（进入文件夹、选文件）。
        PreviewMessage::FolderEntryOpened { path, kind } => {
            let Some(window) = daemon.preview.engine.owner_window else {
                return Task::none();
            };
            let close = daemon.preview.close_preview_session().map(Message::Preview);
            Task::batch([
                close,
                Task::done(Message::Session(
                    window,
                    SessionMessage::PreviewEntryOpened { path, kind },
                )),
            ])
        }
        other => {
            let host = &mut daemon.preview;
            let task = match host.engine.handle(other) {
                Ok(task) => bennu_preview::task::into_iced(task),
                Err(host_message) => host.route_engine_fallback(*host_message),
            };
            task.map(Message::Preview)
        }
    }
}

/// 预览窗尺寸变化的 update 入口（main.rs 直转）：pending resize 匹配
/// 语义 + 底部控件刷新（引擎侧）；文档重排与缩略图档位刷新需会话
/// 体系，在此收口（主软件 handle_auxiliary_window_resized 预览分支的
/// resize_document_preview + refresh_preview_thumbnail_for_size 同批）。
pub(crate) fn handle_window_resized(
    daemon: &mut PickerDaemon,
    window: window::Id,
    width: f32,
    height: f32,
) -> Task<Message> {
    if let Some(task) = daemon
        .preview
        .handle_window_resized_engine(window, width, height)
    {
        return task;
    }
    let preview_size = daemon.preview.engine.preview_size;
    Task::batch([
        bennu_preview::task::into_iced(
            daemon
                .preview
                .engine
                .resize_document_preview(preview_scroll_id(PreviewScrollRegion::Document)),
        )
        .map(Message::Preview),
        refresh_preview_thumbnail_after_resize(daemon),
        // 放大的图要的像素跟着窗口大小变：超大图补读露出来的块，其余按需解原图。
        bennu_preview::task::into_iced(daemon.preview.engine.preview_surface_resized(preview_size))
            .map(Message::Preview),
    ])
}

/// 用户放大预览窗后按新尺寸升级缩略图档位（主软件 refresh_preview_
/// thumbnail_for_size + request_preview_thumbnail_refresh 的 portal 版）：
/// 档位增量不足阈值跳过；就绪表已有足够档位直接换显示；否则入队
/// 预览档位（升级回流走 accept_session_thumbnail_outcome 的档位比较，
/// 不设等待标记——展示已是缩略图，无 Loading 可替换）。
fn refresh_preview_thumbnail_after_resize(daemon: &mut PickerDaemon) -> Task<Message> {
    let host = &daemon.preview;
    let Some((path, current_edge)) = host.displayed_thumbnail_edge() else {
        return Task::none();
    };
    let desired_edge = preview_thumbnail_edge_for_size(host.engine.preview_size);
    if desired_edge <= current_edge.saturating_add(PREVIEW_RESIZE_EXTRA_PIXELS) {
        return Task::none();
    }
    let Some(request_window) = host.engine.owner_window else {
        return Task::none();
    };
    let Some(session) = daemon.windows.get_mut(&request_window) else {
        return Task::none();
    };
    if let Some(ready) = session.thumbnail_ready(&path).cloned() {
        let ready_edge = ready.width.max(ready.height);
        if ready_edge >= desired_edge {
            daemon
                .preview
                .set_thumbnail_display(path, &ready, ready_edge);
            return Task::none();
        }
    }
    let Some(entry) = session.directory_entry_for_path(&path).cloned() else {
        return Task::none();
    };
    let Some(request) = preview_thumbnail_request(&entry, desired_edge) else {
        return Task::none();
    };
    session.enqueue_preview_thumbnail_request(request);
    Task::batch(spawn_thumbnail_tasks(request_window, session))
}

/// 主软件 request_for_entry 的对齐物：非文件/非缩略图支持路径不产生
/// 预览档位请求（视频归缩略图体系但 portal 行内不生成，档位请求与
/// 主软件同门禁）。
fn preview_thumbnail_request(entry: &DirectoryEntry, max_edge: u32) -> Option<ThumbnailRequest> {
    if entry.followed_kind() != FileKind::File
        || !thumbnails::is_supported_thumbnail_media(entry.media_by_name())
    {
        return None;
    }
    Some(ThumbnailRequest::new(
        entry.path(),
        ThumbnailSourceMetadata::from(&entry.metadata()),
        max_edge,
    ))
}

/// 预览档位边长（主软件 preview_thumbnail_edge_for_size 同式）：窗口
/// 内容尺寸长边，钳在 [512, 1024]。
pub(super) fn preview_thumbnail_edge_for_size(size: PreviewSize) -> u32 {
    size.width
        .max(size.height)
        .ceil()
        .max(PREVIEW_THUMBNAIL_MIN_EDGE as f32)
        .min(PREVIEW_THUMBNAIL_MAX_EDGE as f32) as u32
}

impl PreviewHost {
    /// 图片尺寸探测回流（主软件 accept_image_preview_dimensions 的
    /// portal 版；宿主侧逻辑，引擎未迁）：按内容尺寸开窗 + 「缩略图
    /// 先行」首帧接线 + 并行发起原图加载。
    pub(super) fn accept_image_preview_dimensions(
        daemon: &mut PickerDaemon,
        path: PathBuf,
        generation: u64,
        dimensions: Result<ImageProbe, ImageProbeError>,
    ) -> Task<Message> {
        let host = &mut daemon.preview;
        let active_loading = generation == host.engine.original_image_preview_generation
            && matches!(
                &host.engine.preview,
                Some(PreviewState::Loading(current)) if current == &path
            );
        if !active_loading {
            return Task::none();
        }
        let (width, height) = match dimensions {
            // 两帧以上的 GIF/WebP/APNG：改走动图播放。
            Ok(probe) if probe.animated => {
                return bennu_preview::task::into_iced(
                    host.engine.start_animated_image_preview(path),
                )
                .map(Message::Preview);
            }
            Ok(ImageProbe { width, height, .. }) if width > 0 && height > 0 => (width, height),
            Ok(_) => {
                return host
                    .fail_image_preview_dimensions(
                        path,
                        bennu_localization::tr!("Image preview has invalid dimensions"),
                    )
                    .map(Message::Preview)
            }
            Err(ImageProbeError::FfmpegMissing) => {
                return bennu_preview::task::into_iced(host.engine.show_image_tool_required(path))
                    .map(Message::Preview)
            }
            Err(ImageProbeError::Failed(error)) => {
                return host
                    .fail_image_preview_dimensions(path, error)
                    .map(Message::Preview)
            }
        };
        let window_command = bennu_preview::task::into_iced(
            host.engine.fit_image_preview_window(Some((width, height))),
        )
        .map(Message::Preview);
        let cancellation = host
            .engine
            .original_image_preview_cancel
            .clone()
            .expect("image preview generation must own cancellation");
        let bound = host.engine.image_decode_bound();
        let preview_edge =
            preview_thumbnail_edge_for_size(image_preview_size_from_dimensions(width, height));
        let original_command =
            |placeholder: Option<iced::widget::image::Handle>,
             thumbnail: Option<PreviewThumbnailStore>| {
                bennu_preview::task::into_iced(original_image_preview_command(
                    path.clone(),
                    generation,
                    bound,
                    placeholder,
                    cancellation.clone(),
                    thumbnail,
                ))
                .map(Message::Preview)
            };

        // 请求窗已亡或已不含该路径（导航走了）：无档位可查，原图直解
        // （主软件 entry_for_path 为 None 的同款回落）。
        let Some(request_window) = daemon.preview.engine.owner_window else {
            return Task::batch([window_command, original_command(None, None)]);
        };
        let Some(session) = daemon.windows.get_mut(&request_window) else {
            return Task::batch([window_command, original_command(None, None)]);
        };
        let Some(entry) = session.directory_entry_for_path(&path).cloned() else {
            return Task::batch([window_command, original_command(None, None)]);
        };
        let Some(request) = preview_thumbnail_request(&entry, preview_edge) else {
            return Task::batch([window_command, original_command(None, None)]);
        };

        // 预览档位缩略图只从缓存拿；缓存里没有时由解原图顺带存（同一张图不解两遍）。
        let store = Some(PreviewThumbnailStore {
            cache_dir: session.thumbnail_cache_dir().to_path_buf(),
            request: request.clone(),
        });
        // 首帧不变量（主软件同款）：任一就绪缩略图（含列表阶段的
        // 128 档小图）立即铺满上屏，原图并行解码；预览档位缩略图只作
        // 展示替换，永不阻塞原图启动。
        if let Some(ready) = session.thumbnail_ready(&path).cloned() {
            let ready_edge = ready.width.max(ready.height);
            daemon
                .preview
                .set_thumbnail_display(path.clone(), &ready, ready_edge);
            let placeholder = Some(ready.image_handle());
            if preview_edge > ready_edge.saturating_add(PREVIEW_RESIZE_EXTRA_PIXELS) {
                // 已有缩略图明显小于预览档位：缓存里有预览档位的就拿来升级展示。
                session.enqueue_preview_thumbnail_request(request);
                let pump = Task::batch(spawn_thumbnail_tasks(request_window, session));
                return Task::batch([window_command, pump, original_command(placeholder, store)]);
            }
            return Task::batch([window_command, original_command(placeholder, store)]);
        }

        // 无就绪缩略图：缓存里有预览档位的就先铺满上屏，原图解码互不等待。
        // 等待标记只决定读缓存的回流是否替换 Loading 展示（命中判定与标记清理在引擎，见
        // pending_preview_thumbnail_display_matches）。
        let waits_for_thumbnail = session.enqueue_preview_thumbnail_request(request.clone());
        if waits_for_thumbnail {
            daemon.preview.engine.pending_preview_thumbnail_display = Some(
                PendingPreviewThumbnailDisplay::new(path.clone(), generation, request.key()),
            );
        }
        let pump = Task::batch(spawn_thumbnail_tasks(request_window, session));
        Task::batch([window_command, pump, original_command(None, store)])
    }

    /// 尺寸无效/读取失败的统一出口：主软件另弹全局错误 Toast，portal
    /// 无全局通知域，降级为日志 + 关闭会话（窗口此时尚未开启）。
    fn fail_image_preview_dimensions(
        &mut self,
        path: PathBuf,
        error: String,
    ) -> Task<PreviewMessage> {
        tracing::warn!(
            target: "portal::preview",
            path = ?path,
            error = %error,
            "image preview dimensions failed"
        );
        self.close_preview_session()
    }

    /// 引擎不处理变体的宿主路由（视图/滚动/宿主簿记留在宿主侧的部分）。
    pub(super) fn route_engine_fallback(
        &mut self,
        message: PreviewMessage,
    ) -> Task<PreviewMessage> {
        match message {
            PreviewMessage::FileSizeMeasured(measured) => {
                match self.engine.accept_file_size(measured) {
                    None => Task::none(),
                    Some(SizeCheck::TooLarge(task)) => bennu_preview::task::into_iced(task),
                    Some(SizeCheck::Fits {
                        path,
                        classification,
                    }) => self.start_classified_preview(path, classification),
                }
            }
            PreviewMessage::PreviewLoaded(path, outcome) => {
                let (_, task) = self.engine.accept_preview(
                    path,
                    outcome,
                    self.preferences.directory_expand_levels,
                );
                let task = bennu_preview::task::into_iced(task);
                // 预览窗一打开键盘就归预览内容（文本的全选、复制、搜索，音视频的回车、方向键
                // 都不用先点一下）。
                // 本地音频一打开就算波形；网络位置上的要读完整个文件，等用户点「生成波形」。
                let waveform = if self.preview_on_network {
                    Task::none()
                } else {
                    bennu_preview::task::into_iced(self.engine.request_audio_waveform())
                };
                let task = Task::batch([task, waveform]);
                if self.engine.preview_takes_keyboard() {
                    return Task::batch([
                        task,
                        bennu_preview::task::into_iced(
                            bennu_preview::text_preview_viewer::focus_preview_keyboard(),
                        ),
                    ]);
                }
                task
            }
            PreviewMessage::ImagePreviewDimensionsLoaded(..) => {
                unreachable!("尺寸探测回流在 handle_preview_message 入口拦截")
            }
            PreviewMessage::OriginalImagePreviewLoaded(path, generation, outcome) => {
                bennu_preview::task::into_iced(
                    self.engine
                        .accept_original_image_preview(path, generation, outcome),
                )
            }
            PreviewMessage::ZoomTiles(message) => {
                bennu_preview::task::into_iced(self.engine.update_zoom_tiles(message))
            }
            PreviewMessage::AnimatedImagePreviewLoaded(path, generation, outcome) => {
                bennu_preview::task::into_iced(
                    self.engine
                        .accept_animated_image_preview_loaded(path, generation, outcome)
                        .1,
                )
            }
            // SQLite 表格列宽拖拽起点：横坐标来自宿主指针簿记（主软件
            // cursor_position.x 的预览对应物；引擎不持有宿主输入）。
            PreviewMessage::SqliteTablesResizeStarted => {
                match self.preview_window_pointer.get().map(|point| point.x) {
                    Some(x) => bennu_preview::task::into_iced(
                        self.engine.start_sqlite_tables_resize_drag(x),
                    ),
                    None => Task::none(),
                }
            }
            PreviewMessage::DocumentPreview(inner) => self.route_document_preview_message(inner),
            // 图片缩放/平移/重置：面板事件直达引擎（主软件
            // update_preview_image_viewport 的转发）。
            PreviewMessage::PreviewImageViewport(surface, viewport_message) => {
                bennu_preview::task::into_iced(self.engine.update_preview_image_viewport(
                    surface,
                    viewport_message,
                    self.engine.preview_size,
                ))
            }
            // 解码失败重试：重新走分类分发（主软件 retry_image_preview）。
            PreviewMessage::RetryImagePreview(path) => {
                self.open_preview_for_resolved_path(path, FileKind::File)
            }
            // 字号与换行：对话框读主程序记住的值，这里改了只当次有效，不写回。
            PreviewMessage::TextViewer(TextViewerEvent::ChangeView(change)) => {
                self.preferences.text_view = self.preferences.text_view.apply(change);
                Task::none()
            }
            // 音量、播完模式：读主程序记住的值，这里改了只当次有效，不写回（同字号）。
            PreviewMessage::MediaVolumeChanged(volume) => {
                self.engine.set_media_volume(volume);
                Task::none()
            }
            PreviewMessage::MediaEndActionCycled => {
                let action = self
                    .engine
                    .media_settings
                    .end_action
                    .after(&super::DIALOG_AUDIO_END_ACTIONS);
                self.engine.set_media_end_action(action);
                Task::none()
            }
            // 对话框从不设成「播下一首」，引擎不会要下一首；也不做上一张/下一张（同一规矩）。
            PreviewMessage::MediaNextRequested(..) | PreviewMessage::ImageStepRequested(_) => {
                Task::none()
            }
            // 窗口在消息回到宿主前已被关掉时，焦点簿记不能指向已死窗口。
            PreviewMessage::PreviewWindowPresented(window) => {
                if self.engine.preview_window == Some(window) {
                    self.focused_window = Some(window);
                }
                Task::none()
            }
            // 远程下载/右侧面板/设置输入域变体 portal 无对应物（远程管线
            // 不移植、无停靠面板与设置窗），持续丢弃。
            _ => Task::none(),
        }
    }

    fn route_document_preview_message(
        &mut self,
        message: DocumentPreviewMessage,
    ) -> Task<PreviewMessage> {
        match message {
            DocumentPreviewMessage::Prepared(outcome) => {
                // 独立窗口会话的排版视口 = 当前预览窗尺寸（主软件
                // preview_surface_viewport 的 StandaloneWindow 分支）。
                let layout_size = self.engine.preview_size;
                bennu_preview::task::into_iced(self.engine.accept_document_preview_prepared(
                    outcome,
                    layout_size,
                    preview_scroll_id(PreviewScrollRegion::Document),
                ))
            }
            DocumentPreviewMessage::PageRendered(outcome) => {
                bennu_preview::task::into_iced(self.engine.accept_document_page_rendered(outcome))
            }
            // 文档滚动偏移归档到渲染代（None = 过期/非法丢弃）。
            DocumentPreviewMessage::Scrolled {
                key,
                offset_x,
                offset_y,
                viewport_height,
                content_height,
            } => match self.engine.handle_document_preview_scrolled(
                key,
                offset_x,
                offset_y,
                viewport_height,
                content_height,
            ) {
                Some(command) => bennu_preview::task::into_iced(command),
                None => Task::none(),
            },
            DocumentPreviewMessage::Zoomed(zoom) => bennu_preview::task::into_iced(
                self.engine
                    .zoom_document_preview(zoom, preview_scroll_id(PreviewScrollRegion::Document)),
            ),
            DocumentPreviewMessage::PageTurned(turn) => bennu_preview::task::into_iced(
                self.engine
                    .turn_document_page(turn, preview_scroll_id(PreviewScrollRegion::Document)),
            ),
            DocumentPreviewMessage::PageNumberEdited(draft) => {
                bennu_preview::task::into_iced(self.engine.edit_document_page_number(draft))
            }
            DocumentPreviewMessage::PageNumberSubmitted => bennu_preview::task::into_iced(
                self.engine
                    .submit_document_page_number(preview_scroll_id(PreviewScrollRegion::Document)),
            ),
            DocumentPreviewMessage::Text(message) => {
                bennu_preview::task::into_iced(self.engine.handle_document_text(
                    message,
                    preview_scroll_id(PreviewScrollRegion::Document),
                ))
            }
        }
    }

    /// 当前展示若为缩略图首帧，返回（源路径，档位边长）。
    pub(super) fn displayed_thumbnail_edge(&self) -> Option<(PathBuf, u32)> {
        match &self.engine.preview {
            Some(PreviewState::Ready(PreviewContent::Image(ImagePreviewContent::Thumbnail {
                path,
                max_edge,
                ..
            }))) => Some((path.clone(), *max_edge)),
            _ => None,
        }
    }

    /// 缩略图首帧上屏（主软件 thumbnail_preview_content 的 portal 版：
    /// handle 从磁盘缓存路径惰性加载，不驻留像素）。
    fn set_thumbnail_display(&mut self, path: PathBuf, ready: &CachedThumbnail, max_edge: u32) {
        self.engine.preview = Some(PreviewState::Ready(PreviewContent::Image(
            ImagePreviewContent::Thumbnail {
                path,
                handle: ready.image_handle(),
                width: ready.width,
                height: ready.height,
                max_edge,
            },
        )));
    }

    /// 会话缩略图回信的抄送入口（main 层在 SessionMessage::ThumbnailReady
    /// 路径调用；主软件 accept_preview_thumbnail_ready/unavailable 的
    /// portal 版）：命中等待标记 → Loading 换首帧；档位升级 → 替换展示；
    /// 小图不替换大图（迟到不回退；命中判定与标记清理在引擎）。
    pub(crate) fn accept_session_thumbnail_outcome(
        &mut self,
        request: &ThumbnailRequest,
        outcome: &Result<Option<CachedThumbnail>, ThumbnailLoadFailed>,
    ) -> Task<Message> {
        match outcome {
            Ok(Some(ready)) => {
                let ready_edge = ready.width.max(ready.height);
                if self
                    .engine
                    .pending_preview_thumbnail_display_matches(request)
                {
                    self.engine.pending_preview_thumbnail_display = None;
                    self.set_thumbnail_display(request.source.clone(), ready, ready_edge);
                } else if let Some((path, current_edge)) = self.displayed_thumbnail_edge() {
                    if path == request.source && ready_edge >= current_edge {
                        self.set_thumbnail_display(path, ready, ready_edge);
                    }
                }
            }
            Ok(None) | Err(_) => {
                if self
                    .engine
                    .pending_preview_thumbnail_display_matches(request)
                {
                    self.engine.pending_preview_thumbnail_display = None;
                }
            }
        }
        Task::none()
    }
}
