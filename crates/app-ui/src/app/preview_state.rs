//! 预览会话/音视频播放状态机在 bennu-preview 的 PreviewEngine
//! （engine/session.rs + engine/media.rs）；宿主在这里接预览消息：
//! [`FileBrowser::handle_preview_message`] 是唯一入口，引擎自足的变体由
//! 引擎处理，其余变体依赖宿主的扫描选项、视口几何、滚动管线或通知域，
//! 在本模块及子模块里各有一个处理者。宿主域差异以参数/返回值补齐——
//! 全局错误通知（accept_preview 就绪分支与音频跳转失败）经验收结论/错误串
//! 回传，文件夹的自动展开层数实时读取 user_config 传入（引擎配置快照只随
//! 持久化刷新）。

use bennu_preview::engine::SizeCheck;
use bennu_preview::preview_message::ArticleLinkMessage;
use bennu_preview::text_document::TextViewerEvent;
use std::path::PathBuf;

use crate::task::{launching, Task, UiTask};

use super::global_error::GlobalErrorSource;
use super::FileBrowser;
use crate::commands::open_article_link;
use crate::model::{Message, PreviewContent, PreviewMessage};
use bennu_preview::preview_config::MediaEndAction;

mod animated_image;
mod document;
mod folder;
mod image_viewport;
mod original_image;
mod remote_cache;
#[cfg(test)]
mod tests;

fn article_link(message: ArticleLinkMessage) -> Message {
    Message::Preview(PreviewMessage::ArticleLink(message))
}

/// 主程序提供的播完模式（对话框没有「播下一首」）。
const MAIN_APP_END_ACTIONS: [MediaEndAction; 3] = [
    MediaEndAction::Stop,
    MediaEndAction::Repeat,
    MediaEndAction::Next,
];

impl FileBrowser {
    /// 设置载入（启动、启动环境就绪）后把音量和播完模式交给预览引擎。
    pub(crate) fn apply_media_preferences_to_preview(&mut self) {
        self.preview_engine
            .set_media_volume(self.user_config.media_preview_volume);
        self.preview_engine
            .set_media_end_action(self.user_config.media_end_action);
    }

    pub(super) fn handle_preview_message(&mut self, message: PreviewMessage) -> Task<Message> {
        match self.preview_engine.handle(message) {
            Ok(task) => crate::task::Task::preview(task.map(Message::Preview)),
            Err(host_message) => self.handle_host_preview_message(*host_message),
        }
    }

    /// 引擎经 `Err` 还回的变体。与 `PreviewEngine::handle` 的列表互补：
    /// 引擎已处理的变体不会到这里，所以没有兜底分支掩盖遗漏。
    fn handle_host_preview_message(&mut self, message: PreviewMessage) -> Task<Message> {
        match message {
            PreviewMessage::PreviewLoaded(path, outcome) => self.accept_preview(path, outcome),
            PreviewMessage::FileSizeMeasured(measured) => {
                match self.preview_engine.accept_file_size(measured) {
                    None => Task::none(),
                    Some(SizeCheck::TooLarge(task)) => {
                        crate::task::Task::preview(task.map(Message::Preview))
                    }
                    Some(SizeCheck::Fits {
                        path,
                        classification,
                    }) => self.continue_admitted_preview(path, classification),
                }
            }
            PreviewMessage::DocumentPreview(message) => {
                self.handle_document_preview_message(message)
            }
            PreviewMessage::RemotePreviewCache(message) => {
                self.accept_remote_preview_cache_message(message)
            }
            PreviewMessage::AnimatedImagePreviewLoaded(path, generation, outcome) => {
                self.accept_animated_image_preview_loaded(path, generation, outcome)
            }
            PreviewMessage::OriginalImagePreviewLoaded(path, generation, outcome) => {
                self.accept_original_image_preview(path, generation, outcome)
            }
            PreviewMessage::ZoomTiles(message) => crate::task::Task::preview(
                self.preview_engine
                    .update_zoom_tiles(message)
                    .map(Message::Preview),
            ),
            PreviewMessage::RetryImagePreview(path) => self.retry_image_preview(path),
            PreviewMessage::PreviewImageViewport(surface, message) => {
                self.update_preview_image_viewport(surface, message)
            }
            PreviewMessage::ImagePreviewDimensionsLoaded(path, generation, outcome) => {
                self.accept_image_preview_dimensions(path, generation, outcome)
            }
            PreviewMessage::FolderEntryOpened { path, kind } => {
                self.open_folder_preview_entry(path, kind)
            }
            PreviewMessage::ArticleLink(ArticleLinkMessage::Open(target)) => launching(
                |token| open_article_link(target, token),
                |opened| match opened {
                    Ok(Some(place)) => Message::DesktopActivationReceived(place),
                    Ok(None) => article_link(ArticleLinkMessage::Opened(Ok(()))),
                    Err(reason) => article_link(ArticleLinkMessage::Opened(Err(reason))),
                },
            ),
            // 焦点簿记归宿主；窗口在消息回到宿主前已被关掉时，不能让它
            // 指向已死窗口。
            PreviewMessage::PreviewWindowPresented(window) => {
                if self.preview_engine.preview_window == Some(window) {
                    self.focused_window = window;
                }
                Task::none()
            }
            // 字号与换行是主程序设置：改了就记住。
            PreviewMessage::TextViewer(TextViewerEvent::ChangeView(change)) => {
                let view = self.user_config.text_preview_view.apply(change);
                if view == self.user_config.text_preview_view {
                    return Task::none();
                }
                self.user_config.text_preview_view = view;
                self.persist_user_preferences_command()
            }
            // 音频、视频共用的音量是主程序设置：改了就记住（落盘已合并，拖动不会狂写）。
            PreviewMessage::MediaVolumeChanged(volume) => {
                let volume = volume.clamp(0.0, 1.0);
                if volume == self.user_config.media_preview_volume {
                    return Task::none();
                }
                self.user_config.media_preview_volume = volume;
                self.preview_engine.set_media_volume(volume);
                self.persist_user_preferences_command()
            }
            // 播完模式是主程序设置：按主程序的三种轮换，改了就记住。
            PreviewMessage::MediaEndActionCycled => {
                let action = self
                    .user_config
                    .media_end_action
                    .after(&MAIN_APP_END_ACTIONS);
                self.user_config.media_end_action = action;
                self.preview_engine.set_media_end_action(action);
                self.persist_user_preferences_command()
            }
            PreviewMessage::MediaNextRequested(finished, kind) => {
                self.play_next_media(finished, kind)
            }
            PreviewMessage::ImageStepRequested(step) => self.step_preview_image(step),
            engine_message => {
                unreachable!("{engine_message:?} 由 PreviewEngine::handle 处理，不会还给宿主")
            }
        }
    }

    fn accept_preview(
        &mut self,
        path: PathBuf,
        preview_outcome: Result<PreviewContent, String>,
    ) -> Task<Message> {
        let expand_levels = self.preview_directory_expand_levels();
        let on_network_mount = self.path_is_remote_mount(&path);
        let (acceptance, command) =
            self.preview_engine
                .accept_preview(path, preview_outcome, expand_levels);
        if !matches!(
            acceptance,
            bennu_preview::engine::PreviewAcceptance::ContentReady
        ) {
            return crate::task::Task::preview(command.map(Message::Preview));
        }
        self.retract_global_error(GlobalErrorSource::Preview);
        Task::batch([
            crate::task::Task::preview(command.map(Message::Preview)),
            self.preview_content_presented(on_network_mount),
        ])
    }

    /// 内容出现时宿主补的两件；内容到了、面板的会话交给窗口时都走这里。独立预览窗口一打开
    /// 键盘就归预览内容（文本查看器、Markdown 渲染内容、音视频），右侧面板不抢，点一下内容
    /// 才归它。本地音频一打开就算波形；网络挂载上的要读完整个文件，等用户点「生成波形」
    /// （侧边面板的会话不画波形，引擎不算）。
    pub(super) fn preview_content_presented(&mut self, on_network_mount: bool) -> Task<Message> {
        let focus_viewer = self.preview_engine.preview_load_surface
            == bennu_preview::engine::PreviewLoadSurface::StandaloneWindow
            && self.preview_engine.preview_takes_keyboard();
        let waveform = if on_network_mount {
            Task::none()
        } else {
            crate::task::Task::preview(self.preview_engine.request_audio_waveform())
        };
        let focus = if focus_viewer {
            crate::task::Task::preview(bennu_preview::text_preview_viewer::focus_preview_keyboard())
        } else {
            Task::none()
        };
        Task::batch([waveform.map(Message::Preview), focus])
    }
}
