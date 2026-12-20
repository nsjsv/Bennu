//! 选择窗的开与关：开窗时读记忆、建会话、发起首次扫描与聚焦；关窗时写回记忆、给调用方回信。

use bennu_ui_types::window;

use crate::task::{Task, WindowAction};

use crate::dbus_file_chooser::PickerInvocation;
use crate::picker_session::conversion::{ImageSize, PhotoLocation};
use crate::picker_session::{PickerSession, SessionEffect};
use crate::tasks::root_listing_task;
use crate::{location, picker_request, sidebar_bridge, theme, EncoderProbe, Message, PickerDaemon};

pub(crate) fn open_picker_window(
    daemon: &mut PickerDaemon,
    invocation: PickerInvocation,
) -> Task<Message> {
    // WHY：进程常驻后主题不能锁死在登录时刻——用户在主程序换配色后，
    // 旧主题会跟随整个会话。每次开窗重读存储偏好（本地毫秒级 IO）。
    daemon.look = theme::resolve_look(daemon.system_mode);
    theme::apply_interface_language(&theme::state_database_path());
    let PickerInvocation {
        request_path,
        spec,
        parent,
        reply,
    } = invocation;
    // 记忆一次读入（目录 + 视图模式）：旧版文件无 view_mode 字段时
    // serde default 缺省，会话侧回落列表视图。
    let memory = location::load_portal_memory();
    let start = location::resolve_start_directory(
        spec.start_folder.as_deref(),
        memory.remembered_directory(),
    );
    let mut session = PickerSession::new(
        &spec,
        request_path,
        start.clone(),
        memory.display_choices(),
        reply,
    );
    // 调用方限定了格式才可能要转换：那时才去问 ffmpeg 有哪些编码器（进程里问一次）。
    let encoder_probe = match &daemon.conversion_encoders {
        EncoderProbe::Ready(encoders) => {
            session.set_conversion_encoders(encoders.clone());
            Task::none()
        }
        EncoderProbe::NotStarted if !spec.filters.is_empty() => {
            daemon.conversion_encoders = EncoderProbe::Probing;
            Task::perform(
                file_core::available_conversion_encoders(),
                Message::ConversionEncodersProbed,
            )
        }
        EncoderProbe::NotStarted | EncoderProbe::Probing => Task::none(),
    };
    let effects = session.begin();

    // 选择窗的编号只当唯一编号用：Tondo 外壳照会话开窗口（独立 app-id `bennu-filechooser`、自己画顶栏），
    // 保存窗的名字框一打开就拿焦点、主名选上（见 `tondo_shell::footer`）。
    let window_id = window::Id::unique();
    daemon.windows.insert(window_id, session);
    remember_parent(daemon, window_id, parent);
    let mut startup_tasks = Vec::new();
    for effect in effects {
        match effect {
            SessionEffect::NavigateLocation(location) => {
                startup_tasks.push(root_listing_task(
                    &mut daemon.listing_cancels,
                    window_id,
                    location,
                ));
            }
            SessionEffect::LoadSidebarData => {
                startup_tasks.push(sidebar_bridge::sidebar_data_task(window_id));
            }
            _ => {}
        }
    }
    startup_tasks.push(crate::task::window(window_id, WindowAction::GainFocus));
    startup_tasks.push(encoder_probe);
    Task::batch(startup_tasks)
}

/// 保存窗一打开就能打名字：聚焦名字框，选中主名（`报告.pdf` 的 `报告`），扩展名留着。这里是主名有几个字。
pub(crate) fn save_name_focus(session: &PickerSession) -> Option<usize> {
    use unicode_segmentation::UnicodeSegmentation;
    if !matches!(session.kind(), picker_request::PickerKind::SaveFile { .. }) {
        return None;
    }
    let stem = file_core::entry_stem(session.name_input(), file_core::EntryNameKind::File);
    Some(stem.graphemes(true).count())
}

pub(crate) fn remember_portal_memory(
    session: &PickerSession,
    window_size: Option<bennu_ui_types::Size>,
) {
    // last_directory 与 view_mode 同一写入函数整体落盘，避免两个写者
    // 互相覆盖字段。回收站不是目录：不作为下次开窗的起始目录（真实路径
    // 记忆才有导航价值），保留旧记忆的目录，只更新视图模式。
    let last_directory = match session.target_directory() {
        Some(directory) => Some(directory.to_path_buf()),
        None => location::load_portal_memory().last_directory,
    };
    let (sort_column, sort_direction) = session.list_sort().storage_values();
    let memory = location::PortalMemory {
        last_directory,
        view_mode: Some(session.chosen_view_mode().storage_value().to_owned()),
        sort_column: Some(sort_column.to_owned()),
        sort_direction: Some(sort_direction.to_owned()),
        show_hidden: session.shows_hidden(),
        window_width: window_size.map(|size| size.width.round() as u32),
        window_height: window_size.map(|size| size.height.round() as u32),
        sidebar_width: Some(session.sidebar_width().round() as u32),
        remove_photo_location: session.photo_location() == PhotoLocation::Remove,
        shrink_large_images: session.image_size() == ImageSize::Shrunk,
    };
    location::store_portal_memory(&memory);
}

pub(crate) fn close_picker_window(daemon: &mut PickerDaemon, window_id: window::Id) {
    if let Some(cancel) = daemon.conversion_cancels.remove(&window_id) {
        cancel.cancel();
    }
    if let Some(listing) = daemon.listing_cancels.remove(&window_id) {
        listing.cancel();
    }
    crate::session_dispatch::stop_phone_receive(daemon, window_id);
    daemon.pending_parents.remove(&window_id);
    if let Some(session) = daemon.windows.remove(&window_id) {
        // 所有关窗路径（确认/取消/窗口管理器关闭）都汇到这里：记忆在
        // 此单点写回，点 X 关窗也记住视图模式。
        remember_portal_memory(&session, daemon.frames.restored_size(window_id));
        session.window_closed();
    }
}

/// 调用方给的父窗口记着，开窗时挂上去（Tondo 外壳交给平台挂）。
pub(crate) fn remember_parent(
    daemon: &mut PickerDaemon,
    window: window::Id,
    parent: Option<desktop_linux::foreign_parent::ForeignParent>,
) {
    if let Some(parent) = parent {
        daemon.pending_parents.insert(window, parent);
    }
}

/// 关一个选择窗：父窗口不再记着，再关窗口。
pub(crate) fn close_window(daemon: &mut PickerDaemon, window: window::Id) -> Task<Message> {
    daemon.pending_parents.remove(&window);
    crate::task::window(window, WindowAction::Close)
}
