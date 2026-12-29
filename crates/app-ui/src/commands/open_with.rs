//! 打开文件的命令边界：文件类型由 file-core 判（和图标、属性是同一个来源），程序的事交给
//! desktop-linux。判类型可能读文件开头，放在阻塞线程上。

use std::path::{Path, PathBuf};

use crate::task::{launching, Task};
use bennu_tondo::launch_errors::open_error_text;
use bennu_tondo::system_icons::decode_icon;
use desktop_linux::{
    ApplicationIcon, ApplicationLaunch, DefaultOpenings, LaunchContext, OpenError, TerminalChoice,
};
use file_core::mime::MimeDatabase;
use futures::stream::{self, StreamExt};

use super::run_program::{offered_program, OfferedProgram};
use crate::app::open_with::OpenWithMessage;
use crate::model::Message;
use crate::open_with::{OpenWithRequestId, OpenWithTypes};

/// 文件夹的类型名（shared-mime-info 只判文件，GIO 管文件夹叫这个）。
const DIRECTORY: &str = "inode/directory";
/// 程序图标解成多少像素见方：列表里显示 24，留够 2 倍屏。
const ICON_PIXELS: u16 = 48;
/// 同时解几个图标。
const ICON_DECODES_AT_ONCE: usize = 4;

/// 用默认程序打开 `path`。
pub(crate) async fn open_with_default_program(
    path: PathBuf,
    context: &LaunchContext,
) -> Result<(), String> {
    let types = open_with_types(vec![path.clone()]).await?;
    desktop_linux::open_path(&path, &types.listed, context)
        .await
        .map_err(|error| open_error_text(&error))
}

/// 双击用户自己的文件：没有默认程序、本身是个程序的，交回去问要不要运行。
pub(crate) async fn open_or_offer_to_run(
    path: PathBuf,
    context: &LaunchContext,
) -> Result<Option<OfferedProgram>, String> {
    let types = open_with_types(vec![path.clone()]).await?;
    let unclaimed = match desktop_linux::open_path(&path, &types.listed, context).await {
        Ok(()) => return Ok(None),
        Err(error @ OpenError::NoDefaultApplication { .. }) => error,
        Err(error) => return Err(open_error_text(&error)),
    };
    match offered_program(path, &types.listed).await? {
        Some(program) => Ok(Some(program)),
        None => Err(open_error_text(&unclaimed)),
    }
}

/// 一批文件按各自类型的默认程序分组。
pub(crate) async fn plan_default_openings(paths: Vec<PathBuf>) -> Result<DefaultOpenings, String> {
    let files = tokio::task::spawn_blocking(move || {
        let types = MimeDatabase::system();
        paths
            .into_iter()
            .map(|path| {
                let mime_type = type_of(&path, &types);
                (path, mime_type)
            })
            .collect()
    })
    .await
    .map_err(|error| error.to_string())?;
    desktop_linux::default_openings(files)
        .await
        .map_err(|error| open_error_text(&error))
}

/// 正在预览的视频交给默认程序，从 `position` 接着放。
pub(crate) async fn open_video_with_default_program(
    path: PathBuf,
    position: std::time::Duration,
    context: &LaunchContext,
) -> Result<(), String> {
    let types = open_with_types(vec![path.clone()]).await?;
    desktop_linux::open_video_from(&path, &types.listed, position, context)
        .await
        .map_err(|error| open_error_text(&error))
}

/// 对话框打开时：判类型，列这种类型的程序。
pub(crate) fn open_with_listing_command(
    request: OpenWithRequestId,
    paths: Vec<PathBuf>,
) -> Task<Message> {
    Task::perform(
        async move {
            let types = open_with_types(paths).await?;
            let applications = desktop_linux::applications_for_type(
                types.listed.clone(),
                bennu_localization::current_language().locale_tags(),
            )
            .await
            .map_err(|error| open_error_text(&error))?;
            Ok((types, applications))
        },
        move |listing| Message::OpenWith(OpenWithMessage::Listed(request, listing)),
    )
}

pub(crate) fn other_applications_command(request: OpenWithRequestId) -> Task<Message> {
    Task::perform(
        async move {
            desktop_linux::other_applications(bennu_localization::current_language().locale_tags())
                .await
                .map_err(|error| open_error_text(&error))
        },
        move |applications| Message::OpenWith(OpenWithMessage::OthersLoaded(request, applications)),
    )
}

pub(crate) fn open_with_launch_command(
    paths: Vec<PathBuf>,
    launch: ApplicationLaunch,
    default_for: Option<String>,
    terminal: TerminalChoice,
) -> Task<Message> {
    launching(
        async move |activation_token| {
            let context = LaunchContext {
                terminal,
                activation_token,
            };
            desktop_linux::open_paths_with(paths, launch, default_for, &context)
                .await
                .map_err(|error| open_error_text(&error))
        },
        |result| Message::OpenWith(OpenWithMessage::Finished(result)),
    )
}

/// 在用户的图标主题里找到程序图标，交给受限的解码进程解（图标文件可能是别的程序装进来的）。
/// 找不到、解不了（XPM 这类内置解码器不认的、坏文件）的不回，列表里用通用图标。
pub(crate) fn application_icons_command(
    request: OpenWithRequestId,
    icons: Vec<(String, ApplicationIcon)>,
) -> Task<Message> {
    if icons.is_empty() {
        return Task::none();
    }
    Task::perform(
        async move {
            let theme = desktop_linux::icon_theme().await;
            let files = tokio::task::spawn_blocking(move || {
                icons
                    .into_iter()
                    .filter_map(|(desktop_id, icon)| {
                        let file =
                            desktop_linux::application_icon_file(&icon, &theme, ICON_PIXELS)?;
                        Some((desktop_id, file))
                    })
                    .collect::<Vec<_>>()
            })
            .await
            .unwrap_or_default();
            stream::iter(files)
                .map(|(desktop_id, file)| async move {
                    Some((desktop_id, decode_icon(&file, ICON_PIXELS).await?))
                })
                .buffer_unordered(ICON_DECODES_AT_ONCE)
                .filter_map(std::future::ready)
                .collect::<Vec<_>>()
                .await
        },
        move |icons| Message::OpenWith(OpenWithMessage::IconsLoaded(request, icons)),
    )
}

/// 「选择…」：用系统的文件选择窗口挑一个程序。
pub(crate) fn choose_program_command(request: OpenWithRequestId) -> Task<Message> {
    Task::perform(super::choose_file(tr!("Choose a Program")), move |chosen| {
        Message::OpenWith(OpenWithMessage::ProgramChosen(request, chosen))
    })
}

/// 列程序按第一个文件的类型；全部同一类型、又不是文件夹时才能设默认程序。
async fn open_with_types(paths: Vec<PathBuf>) -> Result<OpenWithTypes, String> {
    tokio::task::spawn_blocking(move || {
        let types = MimeDatabase::system();
        let (first, rest) = paths
            .split_first()
            .expect("an open-with request has at least one path");
        let listed = type_of(first, &types);
        let single_type = rest.iter().all(|path| type_of(path, &types) == listed);
        let default_for = (single_type && listed != DIRECTORY).then(|| listed.clone());
        OpenWithTypes {
            listed,
            default_for,
        }
    })
    .await
    .map_err(|error| error.to_string())
}

fn type_of(path: &Path, types: &MimeDatabase) -> String {
    if path.is_dir() {
        DIRECTORY.to_owned()
    } else {
        types.type_of_file(path)
    }
}
