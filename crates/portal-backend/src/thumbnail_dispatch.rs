//! 会话缩略图请求的 main 层翻译：drain 出队 → iced Task::perform →
//! `Message::Session(ThumbnailReady)` 回信。滚动类消息绕过
//! SessionEffect 路径，因此缩略图请求的发起统一挂在
//! `apply_session_message` 收口处（滚动与 update 两条路径都覆盖），
//! 而不是新增 SessionEffect 变体。

use crate::task::Task;
use bennu_ui_types::window;

use crate::picker_session::thumbnails::{DueThumbnail, ThumbnailLoadFailed};
use crate::picker_session::PickerSession;
use crate::{Message, SessionMessage};

/// 会话积攒的缩略图请求出队并发起加载（并发额度由会话层限流）：
/// 结果回信 ThumbnailReady；错误细节在此边界用 tracing 记一次，回信只
/// 携带轻量失败标记——ThumbnailError 不 Clone 而 iced 要求消息 Clone。
pub(crate) fn spawn_thumbnail_tasks(
    window_id: window::Id,
    session: &mut PickerSession,
) -> Vec<Task<Message>> {
    let cache_dir = session.thumbnail_cache_dir().to_path_buf();
    let attribute_reads = attribute_read_task(window_id, session.take_attribute_reads());
    session
        .drain_pending_thumbnail_requests()
        .into_iter()
        .map(|due| {
            let reply_request = due.request().clone();
            let load_cache_dir = cache_dir.clone();
            Task::perform(
                async move {
                    let outcome = match due {
                        DueThumbnail::Row(request) => {
                            thumbnails::load_or_generate_thumbnail(load_cache_dir, request)
                                .await
                                .map(Some)
                        }
                        DueThumbnail::Preview(request) => {
                            thumbnails::load_cached_thumbnail(load_cache_dir, request).await
                        }
                    };
                    outcome.map_err(|error| {
                        tracing::debug!(%error, "文件选择器缩略图生成失败");
                        ThumbnailLoadFailed
                    })
                },
                move |outcome| {
                    Message::Session(
                        window_id,
                        SessionMessage::ThumbnailReady {
                            request: reply_request,
                            outcome,
                        },
                    )
                },
            )
        })
        .chain(attribute_reads)
        .collect()
}

/// 看得见的条目读扩展属性（阻塞读放到阻塞线程）；读到了标签、文件夹样式或封面才回信重画。
fn attribute_read_task(
    window_id: window::Id,
    entries: Vec<file_core::DirectoryEntry>,
) -> Option<Task<Message>> {
    if entries.is_empty() {
        return None;
    }
    Some(
        Task::future(async move {
            let paths: Vec<_> = entries
                .iter()
                .map(|entry| entry.path().to_path_buf())
                .collect();
            let found =
                tokio::task::spawn_blocking(move || file_core::read_entry_attributes(&entries))
                    .await
                    .unwrap_or(false);
            (found, paths)
        })
        .then(move |(found, paths)| {
            if found {
                Task::done(Message::Session(
                    window_id,
                    SessionMessage::EntryAttributesRead { paths },
                ))
            } else {
                Task::none()
            }
        }),
    )
}
