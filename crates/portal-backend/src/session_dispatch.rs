//! 会话消息的分发：手势合成、会话 update、效果翻译成 Task（扫描、滚动、聚焦、转换……）。

use desktop_linux::DesktopClipboardContent;
use iced::window;
use tokio_util::sync::CancellationToken;

use crate::picker_session::paste::{existing_items, ClipboardOffer};
use crate::picker_session::phone_receive::{PhoneReceiveMessage, PhoneReceiveUpdate};
use crate::picker_session::scrollbar::ScrollRequest;
use crate::task::{PortalTask, Task};

use crate::picker_session::{
    self, PickerLocation, SelectionGesture, SessionEffect, SessionMessage, SessionScrollRegion,
};
use crate::tasks::{
    breadcrumb_scroll_to_end_task, columns_rail_scroll_to_end_task, load_path_suggestions_task,
    root_listing_task, scan_location_task, scrollbar_layout_probe_task,
    stabilize_address_input_task,
};
use crate::thumbnail_dispatch::spawn_thumbnail_tasks;
use crate::{
    address_focus_probe, conversion_task, native_window, phone_receive_task, sidebar_bridge, view,
    Message, PickerDaemon,
};

/// 搜索框停笔多久才搜（与主程序同值）：连着打字时不每个字搜一次。
const SEARCH_INPUT_STABILIZATION_DELAY: std::time::Duration = std::time::Duration::from_millis(120);

pub(crate) fn apply_session_message(
    daemon: &mut PickerDaemon,
    window_id: window::Id,
    session_message: SessionMessage,
) -> Task<Message> {
    // 侧栏拖宽按下：在取会话借用前拦截（需读 daemon 的指针簿记定
    // 起点，iced::Point 不进会话层），不进会话 update。
    if matches!(session_message, SessionMessage::SidebarResizeStarted)
        && daemon.windows.contains_key(&window_id)
    {
        sidebar_bridge::start_sidebar_resize(daemon, window_id);
        return Task::none();
    }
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
    // 滚动/滚动条消息由会话滚动子模块处理并批量产出 Task（视口回传
    // 内嵌的会话事件也在子模块内递归路由），不经会话效果路径。
    if session_message.is_scroll_message() {
        let requests = session.handle_scroll_message(session_message);
        let scrolls = crate::task::scroll(window_id, session.request_path(), requests);
        // 滚动路径不经 SessionEffect：缩略图请求同样在这里 drain 发起
        //（滚动正是视口更新 → 新行进入可见区间的触发源）。
        let thumbnail_tasks = spawn_thumbnail_tasks(window_id, session);
        return Task::batch(std::iter::once(scrolls).chain(thumbnail_tasks));
    }
    // 手势由这里按修饰键合成：视图只报裸点击。
    let gesture = if daemon.keyboard_modifiers.shift() {
        SelectionGesture::Extend
    } else if daemon.keyboard_modifiers.control() {
        SelectionGesture::Toggle
    } else {
        SelectionGesture::Replace
    };
    let session_message = match session_message {
        SessionMessage::EntryClicked { path, .. } => SessionMessage::EntryClicked { path, gesture },
        // 右键菜单开在指针处（窗口坐标；会话不碰界面类型，换成它的点）。
        SessionMessage::EntryRightClicked { path, .. } => SessionMessage::EntryRightClicked {
            path,
            at: pointer_point(&daemon.cursor_position),
        },
        SessionMessage::BlankRightClicked { .. } => SessionMessage::BlankRightClicked {
            at: pointer_point(&daemon.cursor_position),
        },
        // 框选：Ctrl 加在原来的选中上，别的都是新选。
        SessionMessage::MarqueePressed { region, at, .. } => SessionMessage::MarqueePressed {
            region,
            at,
            gesture: if daemon.keyboard_modifiers.control() {
                SelectionGesture::Toggle
            } else {
                SelectionGesture::Replace
            },
        },
        SessionMessage::ColumnEntryClicked { lane, path, .. } => {
            SessionMessage::ColumnEntryClicked {
                lane,
                path,
                gesture,
            }
        }
        other => other,
    };
    // 根目录扫描回填（初始打开或导航完成）：面包屑已按新目录布局，
    // 此时滚尾才有效——初始深层目录的揭示只能靠这个钩子（窗口构建
    // 时刻 UI 还不存在，open_picker_window 里挂 scroll_to 无效）。
    let is_root_scan_ready = matches!(
        &session_message,
        SessionMessage::ScanReady(result) if result.location == *session.location()
    );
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
        let input_id = view::address_input_id(session.request_path());
        Task::iced(iced::Task::batch([
            iced::widget::operation::focus(input_id.clone()),
            iced::widget::operation::select_all(input_id),
        ]))
    } else {
        Task::none()
    };
    let cursor_task = if begins_address_with_text && session.address_editing().is_some() {
        let input_id = view::address_input_id(session.request_path());
        Task::iced(iced::Task::batch([
            iced::widget::operation::focus(input_id.clone()),
            iced::widget::operation::move_cursor_to_end(input_id),
        ]))
    } else if wants_address_cursor_end {
        Task::iced(iced::widget::operation::move_cursor_to_end(
            view::address_input_id(session.request_path()),
        ))
    } else {
        Task::none()
    };
    // 根目录扫描回填的滚尾。
    let breadcrumb_reveal_task = if is_root_scan_ready {
        breadcrumb_scroll_to_end_task(session)
    } else {
        Task::none()
    };
    let task = match effect {
        // 导航类扫描：除扫描与布局探针外，面包屑滚到最右以揭示当前
        // 目录段。scroll_to 可穿透惯性滚动的包装（operate 逐字转发内层），
        // Id 已按请求路径命名空间不会串窗。
        SessionEffect::NavigateLocation(location) => Task::batch([
            root_listing_task(&mut daemon.listing_cancels, window_id, location),
            breadcrumb_scroll_to_end_task(session),
            scrollbar_layout_probe_task(window_id, session),
        ]),
        // 展开行扫描：只扫描 + 核实滚动条溢出，不滚面包屑（展开与
        // 当前目录段无关，强滚会打断用户正在看的面包屑位置）。
        SessionEffect::ScanDirectory(directory) => Task::batch([
            scan_location_task(
                window_id,
                PickerLocation::Directory(directory),
                CancellationToken::new(),
            ),
            scrollbar_layout_probe_task(window_id, session),
        ]),
        // 重读（文件夹有变化、F5）：只扫描 + 核实滚动条，列表不清、面包屑不动。
        SessionEffect::Rescan(locations) => {
            let mut tasks = vec![scrollbar_layout_probe_task(window_id, session)];
            for location in locations {
                tasks.push(if location == *session.location() {
                    root_listing_task(&mut daemon.listing_cancels, window_id, location)
                } else {
                    scan_location_task(window_id, location, CancellationToken::new())
                });
            }
            Task::batch(tasks)
        }
        // 多栏打开新栏需要扫描：扫描 + 横向滚到最右 + 探针（新栏视
        // 口缓存驱动键盘揭示与缩略图）。
        SessionEffect::ColumnScanAndReveal(directory) => Task::batch([
            scan_location_task(
                window_id,
                PickerLocation::Directory(directory),
                CancellationToken::new(),
            ),
            columns_rail_scroll_to_end_task(session),
            scrollbar_layout_probe_task(window_id, session),
        ]),
        // 多栏栏链延伸但无需扫描（内容已有缓存）：只横向滚到最右。
        SessionEffect::ScrollColumnsRailToEnd => Task::batch([
            columns_rail_scroll_to_end_task(session),
            scrollbar_layout_probe_task(window_id, session),
        ]),
        // 多栏键盘揭示：该栏 scroll_to + 布局探针（同步视口缓存）。
        SessionEffect::ScrollColumnLaneTo { lane, offset_y } => {
            let region = SessionScrollRegion::ColumnsLane(lane);
            crate::task::scroll(
                window_id,
                session.request_path(),
                [
                    ScrollRequest::ScrollTo {
                        region,
                        x: 0.0,
                        y: offset_y,
                    },
                    ScrollRequest::MeasureLayout(region),
                ],
            )
        }
        SessionEffect::StabilizeAddressInput { request } => {
            stabilize_address_input_task(window_id, request)
        }
        SessionEffect::LoadPathSuggestions { request } => {
            load_path_suggestions_task(window_id, request)
        }
        SessionEffect::VerifyScrollbarLayout => scrollbar_layout_probe_task(window_id, session),
        // 侧栏数据一次性加载（打开时读一次）。
        SessionEffect::LoadSidebarData => sidebar_bridge::sidebar_data_task(window_id),
        // 未挂载设备：挂载回信携带目标路径/错误。
        SessionEffect::DeviceAction(id, action) => {
            sidebar_bridge::device_action_task(window_id, id, action)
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
        // 键盘导航滚动跟随：scroll_to 可穿透惯性滚动的包装直达内层
        // scrollable（Id 按请求路径命名空间不会串窗）；只对 List 发布局
        // 探针，回信纠偏视口缓存。
        SessionEffect::ScrollListTo { offset_y } => {
            let region = SessionScrollRegion::List;
            crate::task::scroll(
                window_id,
                session.request_path(),
                [
                    ScrollRequest::ScrollTo {
                        region,
                        x: 0.0,
                        y: offset_y,
                    },
                    ScrollRequest::MeasureLayout(region),
                ],
            )
        }
        SessionEffect::Confirmed(paths) => {
            tracing::info!("选择完成：{} 个条目", paths.len());
            native_window::close_window(daemon, window_id)
        }
        SessionEffect::Dismissed => native_window::close_window(daemon, window_id),
        SessionEffect::PrepareFiles(pending) => {
            let cancel = tokio_util::sync::CancellationToken::new();
            daemon.conversion_cancels.insert(window_id, cancel.clone());
            conversion_task::conversion_task(window_id, pending, cancel)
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
        SessionEffect::FocusSearchInput => {
            let input = view::search_input_id(session.request_path());
            Task::iced(iced::Task::batch([
                iced::widget::operation::focus(input.clone()),
                iced::widget::operation::select_all(input),
            ]))
        }
        SessionEffect::CopyText(text) => Task::iced(iced::clipboard::write(text)),
        SessionEffect::FocusRenameInput => {
            let input = view::rename_input_id(session.request_path());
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
            Task::iced(iced::Task::batch([
                iced::widget::operation::focus(input.clone()),
                iced::widget::operation::select_range(input, 0, stem),
            ]))
        }
        SessionEffect::RenameEntry { path, name } => Task::perform(
            async move {
                file_core::rename_entry(path, name)
                    .await
                    .map_err(|error| error.to_string())
            },
            move |result| Message::Session(window_id, SessionMessage::EntryRenamed { result }),
        ),
        SessionEffect::ReadClipboard => {
            let clipboard = daemon
                .natives
                .get(&window_id)
                .and_then(native_window::NativeWindowState::clipboard);
            Task::perform(read_clipboard_offer(clipboard), move |offer| {
                Message::Session(window_id, SessionMessage::ClipboardRead(offer))
            })
        }
        SessionEffect::SavePastedImage { path, bytes } => Task::perform(
            async move {
                file_core::create_file_with_contents_at_available_name(path, bytes.to_vec())
                    .await
                    .map_err(|error| error.to_string())
            },
            move |saved| Message::Session(window_id, SessionMessage::PastedImageSaved(saved)),
        ),
        SessionEffect::TrashEntries(paths) => Task::perform(
            async move {
                let mut failures = Vec::new();
                for path in paths {
                    if let Err(error) = file_core::trash_path(&path, CancellationToken::new()).await
                    {
                        failures.push(error.to_string());
                    }
                }
                (!failures.is_empty()).then(|| failures.join("\n"))
            },
            move |failure| Message::Session(window_id, SessionMessage::EntriesTrashed { failure }),
        ),
        SessionEffect::FocusNewFolderName => {
            let input = view::new_folder_input_id(session.request_path());
            Task::iced(iced::Task::batch([
                iced::widget::operation::focus(input.clone()),
                iced::widget::operation::select_all(input),
            ]))
        }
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
        breadcrumb_reveal_task,
        Task::batch(thumbnail_tasks),
        preview_thumbnail_task,
    ])
}

/// 左键按下后探查地址输入框焦点：仅窗口处于编辑态时发起（主软件
/// handle_window_pointer_pressed 里 AddressInputFocusChecked 的机制照搬
/// ——text_input 在点击落到自身 bounds 之外时会自行失焦，控件消息先于
/// 本 subscription 消息入队，探查时焦点已就位，结果可信）。
pub(crate) fn check_address_input_focus(
    daemon: &PickerDaemon,
    window_id: window::Id,
) -> Task<Message> {
    let Some(session) = daemon.windows.get(&window_id) else {
        return Task::none();
    };
    if session.address_editing().is_none() {
        return Task::none();
    }
    Task::iced(iced::advanced::widget::operate(
        address_focus_probe::AddressInputFocusCheck::new(
            window_id,
            view::address_input_id(session.request_path()),
        ),
    ))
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

/// 指针在窗口里的位置（右键菜单开在这里）；还没记到就放左上角。
fn pointer_point(
    pointer: &bennu_theme::pointer_tracker::PointerPosition,
) -> picker_session::marquee::AreaPoint {
    let position = pointer.get().unwrap_or(iced::Point::ORIGIN);
    picker_session::marquee::AreaPoint {
        x: position.x,
        y: position.y,
    }
}

/// 读剪贴板：文件（看过是文件夹还是文件）、图片，别的（文字、空的、读不了、窗口没挂上数据设备）
/// 都算没有。
async fn read_clipboard_offer(
    clipboard: Option<desktop_linux::WaylandDataDevice>,
) -> ClipboardOffer {
    let Some(clipboard) = clipboard else {
        return ClipboardOffer::Nothing;
    };
    match desktop_linux::read_desktop_clipboard(&clipboard).await {
        Ok(Some(DesktopClipboardContent::Files(selection))) => {
            let paths = selection.paths;
            let items = tokio::task::spawn_blocking(move || existing_items(paths))
                .await
                .unwrap_or_default();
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
        Err(error) => {
            tracing::warn!(%error, "选择窗读不了剪贴板");
            ClipboardOffer::Nothing
        }
    }
}

/// 停掉这个窗口的「从手机接收」服务（关掉面板、收完一批、关窗）。
pub(crate) fn stop_phone_receive(daemon: &mut PickerDaemon, window_id: window::Id) {
    if let Some(stop) = daemon.phone_receives.remove(&window_id) {
        stop.cancel();
    }
}
