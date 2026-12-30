//! 会话消息的分发：手势合成、会话 update、效果翻译成 Task（扫描、滚动、聚焦、转换……）。

use file_operations::file_error_text;
use desktop_linux::DesktopClipboardContent;
use bennu_ui_types::window;
use tokio_util::sync::CancellationToken;

use crate::picker_session::paste::{existing_items, ClipboardOffer};
use crate::picker_session::phone_receive::{PhoneReceiveMessage, PhoneReceiveUpdate};
use crate::task::{self, ClipboardBytes, PortalField, PortalRequest, Task, TextSelection};

use crate::picker_session::{self, PickerLocation, SessionEffect, SessionMessage};
use crate::tasks::{
    load_path_suggestions_task, root_listing_task, scan_location_task, stabilize_address_input_task,
};
use crate::thumbnail_dispatch::spawn_thumbnail_tasks;
use crate::{conversion_task, phone_receive_task, sidebar_bridge, Message, PickerDaemon};

/// 搜索框停笔多久才搜（与主程序同值）：连着打字时不每个字搜一次。
const SEARCH_INPUT_STABILIZATION_DELAY: std::time::Duration = std::time::Duration::from_millis(120);

pub(crate) fn apply_session_message(
    daemon: &mut PickerDaemon,
    window_id: window::Id,
    session_message: SessionMessage,
) -> Task<Message> {
    // 转换结束（成功、取消、失败）：停转换用的句柄不再需要。
    if matches!(session_message, SessionMessage::ConversionFinished { .. }) {
        daemon.conversion_cancels.remove(&window_id);
    }
    // 从手机收完一批：服务停下（一次一批）。
    if matches!(
        session_message,
        SessionMessage::PhoneReceive(PhoneReceiveMessage::Updated(
            PhoneReceiveUpdate::Finished { .. }
        ))
    ) {
        stop_phone_receive(daemon, window_id);
    }
    let Some(session) = daemon.windows.get_mut(&window_id) else {
        return Task::none();
    };
    // 预览首帧/档位升级回流：缩略图回信先抄送预览宿主（引擎按等待
    // 标记与当前展示判定收货，迟到小图不回退），与会话行内显示互不
    // 影响（主软件 accept_preview_thumbnail_ready 的 Purpose::Preview
    // 分支对齐；预览属全进程，不按未窗过濾）。
    let preview_thumbnail_task = match &session_message {
        SessionMessage::ThumbnailReady { request, outcome } => daemon
            .preview
            .accept_session_thumbnail_outcome(request, outcome),
        _ => Task::none(),
    };
    // 会话消息的判别式须在 update 消费前留存；聚焦与否按 update 之后的
    // 会话状态裁决（点面包屑当前段进编辑的判定在会话内完成，pre-state
    // 还没有会话，提前算会漏聚焦）。
    let may_begin_address_editing = matches!(
        session_message,
        SessionMessage::AddressEditingStarted | SessionMessage::BreadcrumbActivated { .. }
    );
    // 打 `/`、`~` 进的编辑：草稿就是这个字，光标放在它后面接着打，不全选。
    let begins_address_with_text = matches!(
        session_message,
        SessionMessage::AddressEditingStartedWith { .. }
    );
    // 键盘补全把建议写入草稿后，光标必须落到草稿末尾（主软件
    // move_cursor_to_end 同步）；仅凭 text_input 刷新不会移动光标。
    let wants_address_cursor_end =
        matches!(session_message, SessionMessage::CompleteSuggestion { .. });
    let effect = session.update(session_message);
    // 会话消息统一收口处的缩略图泵：ThumbnailReady 回信处理完也走到这
    // 里再 drain，腾出的并发额度自然补位，无需定时器。
    let thumbnail_tasks = spawn_thumbnail_tasks(window_id, session);
    // 进入编辑的两条路径都要聚焦 + 全选：点击地址栏空白（恒真）、
    // 点击面包屑当前段（post-state 有会话才真）。
    let wants_address_focus = may_begin_address_editing && session.address_editing().is_some();
    let focus_task = if wants_address_focus {
        task::focus(
            session.request_path(),
            PortalField::Address,
            TextSelection::All,
        )
    } else {
        Task::none()
    };
    let cursor_task = if begins_address_with_text && session.address_editing().is_some() {
        let request_path = session.request_path();
        task::focus(request_path, PortalField::Address, TextSelection::Keep)
            .chain(task::move_cursor_to_end(request_path, PortalField::Address))
    } else if wants_address_cursor_end {
        task::move_cursor_to_end(session.request_path(), PortalField::Address)
    } else {
        Task::none()
    };
    let task = match effect {
        // 导航：读新位置（面包屑滑到最右由路径栏自己做）。
        SessionEffect::NavigateLocation(location) => {
            root_listing_task(&mut daemon.listing_cancels, window_id, location)
        }
        // 展开一行、多栏开一栏：读那个文件夹。
        SessionEffect::ScanDirectory(directory, cancellation) => scan_location_task(
            window_id,
            PickerLocation::Directory(directory),
            cancellation,
        ),
        // 重读（文件夹有变化、F5）：列表不清、面包屑不动。
        SessionEffect::Rescan(locations) => {
            let mut tasks = Vec::new();
            for location in locations {
                tasks.push(if location == *session.location() {
                    root_listing_task(&mut daemon.listing_cancels, window_id, location)
                } else {
                    scan_location_task(window_id, location, CancellationToken::new())
                });
            }
            Task::batch(tasks)
        }
        SessionEffect::StabilizeAddressInput { request } => {
            stabilize_address_input_task(window_id, request)
        }
        SessionEffect::LoadPathSuggestions { request } => {
            load_path_suggestions_task(window_id, request)
        }
        // 侧栏数据一次性加载（打开时读一次，设备除外）。
        SessionEffect::LoadSidebarData => sidebar_bridge::sidebar_data_task(window_id),
        // 未挂载设备：挂载回信携带目标路径/错误。
        SessionEffect::DeviceAction(device, action) => {
            sidebar_bridge::device_action_task(window_id, device, action)
        }
        SessionEffect::UnlockDevice(attempt) => {
            sidebar_bridge::unlock_device_task(window_id, attempt)
        }
        // 网络连接：先查主程序已存凭证（密钥环），查不到按无 app 凭证
        // 挂载——选择器没有凭据表单，失败只在侧栏提示（app-ui 手动连接
        // 的 lookup 流程裁剪版）。
        SessionEffect::MountConnection(id) => {
            sidebar_bridge::mount_connection_task(window_id, session, id)
        }
        SessionEffect::CheckAnswer(unchecked) => {
            Task::perform(picker_session::check_answer(unchecked), move |checked| {
                Message::Session(window_id, SessionMessage::AnswerChecked(checked))
            })
        }
        // 盘到时间不答、什么都没有的都当文件夹进去：列表那里会说在读、读不了。
        SessionEffect::LookAtTypedPath(path) => Task::perform(
            async move {
                let kind = crate::location::kind_in_time(&path).await;
                (path, kind.unwrap_or(file_core::FileKind::Directory))
            },
            move |(path, kind)| {
                Message::Session(window_id, SessionMessage::OpenedByPath { path, kind })
            },
        ),
        SessionEffect::Confirmed(paths) => {
            tracing::info!("选择完成：{} 个条目", paths.len());
            crate::picker_windows::close_window(daemon, window_id)
        }
        SessionEffect::Dismissed => crate::picker_windows::close_window(daemon, window_id),
        SessionEffect::PrepareFiles(pending) => {
            let encoders = session.conversion_encoders().clone();
            let cancel = tokio_util::sync::CancellationToken::new();
            daemon.conversion_cancels.insert(window_id, cancel.clone());
            conversion_task::conversion_task(window_id, pending, encoders, cancel)
        }
        SessionEffect::StabilizeSearchInput { generation } => Task::perform(
            tokio::time::sleep(SEARCH_INPUT_STABILIZATION_DELAY),
            move |_| {
                Message::Session(
                    window_id,
                    SessionMessage::SearchInputStabilized { generation },
                )
            },
        ),
        SessionEffect::FocusSearchInput => task::focus(
            session.request_path(),
            PortalField::Search,
            TextSelection::All,
        ),
        SessionEffect::CopyText(text) => Task::request(PortalRequest::WriteClipboard(text)),
        SessionEffect::FocusRenameInput => {
            let stem = session.rename_draft().map_or(0, |draft| {
                use unicode_segmentation::UnicodeSegmentation;
                let kind = if draft.path.is_dir() {
                    file_core::EntryNameKind::Directory
                } else {
                    file_core::EntryNameKind::File
                };
                file_core::entry_stem(&draft.name, kind)
                    .graphemes(true)
                    .count()
            });
            task::focus(
                session.request_path(),
                PortalField::Rename,
                TextSelection::Range {
                    start: 0,
                    end: stem,
                },
            )
        }
        SessionEffect::RenameEntry { path, name } => Task::perform(
            async move {
                file_core::rename_entry(path, name)
                    .await
                    .map_err(|error| file_error_text(&error))
            },
            move |result| Message::Session(window_id, SessionMessage::EntryRenamed { result }),
        ),
        SessionEffect::ReadClipboard => task::read_clipboard(window_id).then(move |read| {
            Task::perform(clipboard_offer(read), move |offer| {
                Message::Session(window_id, SessionMessage::ClipboardRead(offer))
            })
        }),
        SessionEffect::SavePastedImage { path, bytes } => Task::perform(
            async move {
                file_core::create_file_with_contents_at_available_name(path, bytes.to_vec())
                    .await
                    .map_err(|error| file_error_text(&error))
            },
            move |saved| Message::Session(window_id, SessionMessage::PastedImageSaved(saved)),
        ),
        SessionEffect::TrashEntries(paths) => Task::perform(
            async move {
                let mut failures = Vec::new();
                for path in paths {
                    if let Err(error) = file_core::trash_path(&path, CancellationToken::new()).await
                    {
                        failures.push(file_error_text(&error));
                    }
                }
                (!failures.is_empty()).then(|| failures.join("\n"))
            },
            move |failure| Message::Session(window_id, SessionMessage::EntriesTrashed { failure }),
        ),
        SessionEffect::FocusNewFolderName => task::focus(
            session.request_path(),
            PortalField::NewFolderName,
            TextSelection::All,
        ),
        SessionEffect::CreateFolder(path) => Task::perform(
            picker_session::new_folder::create_folder(path),
            move |result| Message::Session(window_id, SessionMessage::NewFolderCreated { result }),
        ),
        SessionEffect::StartPhoneReceive => {
            stop_phone_receive(daemon, window_id);
            let stop = tokio_util::sync::CancellationToken::new();
            daemon.phone_receives.insert(window_id, stop.clone());
            phone_receive_task::phone_receive_task(window_id, stop)
        }
        SessionEffect::StopPhoneReceive => {
            stop_phone_receive(daemon, window_id);
            Task::none()
        }
        SessionEffect::CancelConversion => {
            if let Some(cancel) = daemon.conversion_cancels.get(&window_id) {
                cancel.cancel();
            }
            Task::none()
        }
        SessionEffect::None => Task::none(),
    };
    Task::batch([
        task,
        focus_task,
        cursor_task,
        Task::batch(thumbnail_tasks),
        preview_thumbnail_task,
    ])
}

/// 探查回信：失焦且编辑会话仍在（未被同批的提交/取消消费，如点击
/// 建议行先提交导航）才取消编辑——与主软件 AddressInputFocusChecked
/// 处理里的 checked_session_is_current 复核同构。
pub(crate) fn handle_address_input_focus_checked(
    daemon: &mut PickerDaemon,
    window_id: window::Id,
    is_focused: bool,
) -> Task<Message> {
    if is_focused {
        return Task::none();
    }
    let session_still_editing = daemon
        .windows
        .get(&window_id)
        .is_some_and(|session| session.address_editing().is_some());
    if session_still_editing {
        apply_session_message(daemon, window_id, SessionMessage::AddressEditingCancelled)
    } else {
        Task::none()
    }
}

/// 剪贴板里能粘贴的：文件（看过是文件夹还是文件）、图片；文字、空的算没有。
async fn clipboard_offer(read: ClipboardBytes) -> ClipboardOffer {
    let content = read.and_then(|found| match found {
        Some((mime, bytes)) => {
            desktop_linux::parse_desktop_clipboard(&mime, bytes).map_err(|error| error.to_string())
        }
        None => Ok(None),
    });
    match content {
        Ok(Some(DesktopClipboardContent::Files(selection))) => {
            let paths = selection.paths;
            let items = tokio::task::spawn_blocking(move || existing_items(paths))
                .await
                .expect("看文件信息的任务不会崩");
            if items.is_empty() {
                ClipboardOffer::Nothing
            } else {
                ClipboardOffer::Files(items)
            }
        }
        Ok(Some(DesktopClipboardContent::Image(image))) => ClipboardOffer::Image {
            extension: image.extension,
            bytes: image.bytes.into(),
        },
        Ok(Some(DesktopClipboardContent::Text(_)) | None) => ClipboardOffer::Nothing,
        Err(error) => ClipboardOffer::Unreadable(error),
    }
}

/// 停掉这个窗口的「从手机接收」服务（关掉面板、收完一批、关窗）。
pub(crate) fn stop_phone_receive(daemon: &mut PickerDaemon, window_id: window::Id) {
    if let Some(stop) = daemon.phone_receives.remove(&window_id) {
        stop.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn pasted_bytes_become_files_an_image_nothing_or_the_reason() {
        let folder = tempfile::tempdir().expect("folder");
        let file = folder.path().join("a.txt");
        std::fs::write(&file, b"a").expect("write");
        let copied = format!(
            "file://{}\nfile://{}/gone\n",
            file.display(),
            folder.path().display()
        );

        let files =
            clipboard_offer(Ok(Some(("text/uri-list".to_owned(), copied.into_bytes())))).await;
        let image = clipboard_offer(Ok(Some(("image/png".to_owned(), vec![1, 2])))).await;
        let text = clipboard_offer(Ok(Some(("text/plain".to_owned(), b"hello".to_vec())))).await;
        let failed = clipboard_offer(Err("gone".to_owned())).await;

        assert!(
            matches!(&files, ClipboardOffer::Files(items) if items.len() == 1 && items[0].0 == file),
            "{files:?}"
        );
        assert!(
            matches!(&image, ClipboardOffer::Image { extension, bytes } if extension == "png" && bytes[..] == [1, 2]),
            "{image:?}"
        );
        assert!(matches!(text, ClipboardOffer::Nothing), "{text:?}");
        assert!(
            matches!(&failed, ClipboardOffer::Unreadable(problem) if problem == "gone"),
            "{failed:?}"
        );
    }
}
