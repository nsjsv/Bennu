//! 选择窗的开与关：开窗时读记忆、建会话、发起首次扫描与聚焦；关窗时写回记忆、给调用方回信。

use bennu_preview::commands::preview::measure_preview_display_command;
use iced::window;

use crate::task::{PortalField, PortalTask, Task, TextSelection, WindowAction};

use crate::dbus_file_chooser::PickerInvocation;
use crate::picker_session::conversion::{ImageSize, PhotoLocation};
use crate::picker_session::{PickerSession, SessionEffect};
use crate::tasks::root_listing_task;
use crate::{
    location, native_window, picker_request, sidebar_bridge, theme, view, EncoderProbe, Message,
    PickerDaemon,
};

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
    let name_focus = save_name_focus(&session);
    let request_path = session.request_path().to_owned();

    let settings = window::Settings {
        size: memory.window_size().unwrap_or_else(view::window_size),
        min_size: Some(view::window_min_size()),
        resizable: true,
        // 选择窗自己画顶栏（与主程序同一套嵌入式外壳）。
        decorations: false,
        // 关闭请求自己处理：拖放线程借着这个窗口，要先停下它才能关（见 native_window）。
        exit_on_close_request: false,
        ..window::Settings::default()
    };
    // 独立 app-id：用户能按它写窗口规则（调用方没给父窗口时选择窗不会自动悬浮），与 app-ui
    // 的 bennu-* 窗口家族保持同一命名约定。
    let mut settings = settings;
    settings.platform_specific.application_id = "bennu-filechooser".to_owned();
    let (window_id, open_task) = window::open(settings);
    daemon.windows.insert(window_id, session);

    // begin() 声明开窗所需效果（侧栏数据加载 + 初始导航），此处统一
    // 翻译，与 apply_session_message 同一翻译责任；开窗路径不经会话
    // update。扫描只翻任务本身——窗口 UI 尚未构建，面包屑滚尾挂了也
    // 无效，初始深层目录的揭示由 ScanReady 回填时的滚尾钩子完成。
    // 窗口打开时它的界面已经建好（iced_winit 先建界面再报告打开），聚焦接在打开之后才落得到。
    // 原生窗口（拖文件进来、挂到调用方窗口下面）也要等窗口建好才拿得到。预览要的屏幕也等它建好再量
    // （量的是最近打开的窗口所在的屏幕），选择窗里第一次按空格就按屏幕开窗。
    native_window::remember_parent(daemon, window_id, parent);
    let mut startup_tasks = vec![Task::iced(open_task).then(move |_| {
        let focus = match name_focus {
            Some(stem_end) => crate::task::focus(
                &request_path,
                PortalField::SaveName,
                TextSelection::Range {
                    start: 0,
                    end: stem_end,
                },
            ),
            None => Task::none(),
        };
        Task::batch([
            focus,
            native_window::native_window_task(window_id),
            Task::preview(measure_preview_display_command()).map(Message::Preview),
        ])
    })];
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

pub(crate) fn remember_portal_memory(session: &PickerSession, window_size: Option<iced::Size>) {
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
    native_window::forget_native_window(daemon, window_id);
    if let Some(session) = daemon.windows.remove(&window_id) {
        // 所有关窗路径（确认/取消/窗口管理器关闭）都汇到这里：记忆在
        // 此单点写回，点 X 关窗也记住视图模式。
        remember_portal_memory(&session, daemon.frames.restored_size(window_id));
        session.window_closed();
    }
}
