//! 打开文件的命令边界：文件类型由 file-core 判（和图标、属性是同一个来源），程序的事交给
//! desktop-linux。判类型可能读文件开头，放在阻塞线程上。

use std::path::{Path, PathBuf};

use crate::task::Task;
use desktop_linux::{
    ApplicationIcon, ApplicationLaunch, DefaultOpenings, OpenError, TerminalChoice,
};
use file_core::mime::MimeDatabase;
use futures::stream::{self, StreamExt};
use sandboxed_decoding::protocol::{DecodeBound, RasterSource};
use sandboxed_decoding::{BuiltinOutcome, DecoderPool, SourceFile};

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
    terminal: &TerminalChoice,
) -> Result<(), String> {
    let types = open_with_types(vec![path.clone()]).await?;
    desktop_linux::open_path(&path, &types.listed, terminal)
        .await
        .map_err(|error| error.to_string())
}

/// 双击用户自己的文件：没有默认程序、本身是个程序的，交回去问要不要运行。
pub(crate) async fn open_or_offer_to_run(
    path: PathBuf,
    terminal: &TerminalChoice,
) -> Result<Option<OfferedProgram>, String> {
    let types = open_with_types(vec![path.clone()]).await?;
    let unclaimed = match desktop_linux::open_path(&path, &types.listed, terminal).await {
        Ok(()) => return Ok(None),
        Err(error @ OpenError::NoDefaultApplication { .. }) => error,
        Err(error) => return Err(error.to_string()),
    };
    match offered_program(path, &types.listed).await? {
        Some(program) => Ok(Some(program)),
        None => Err(unclaimed.to_string()),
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
        .map_err(|error| error.to_string())
}

/// 正在预览的视频交给默认程序，从 `position` 接着放。
pub(crate) async fn open_video_with_default_program(
    path: PathBuf,
    position: std::time::Duration,
    terminal: &TerminalChoice,
) -> Result<(), String> {
    let types = open_with_types(vec![path.clone()]).await?;
    desktop_linux::open_video_from(&path, &types.listed, position, terminal)
        .await
        .map_err(|error| error.to_string())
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
            .map_err(|error| error.to_string())?;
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
                .map_err(|error| error.to_string())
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
    Task::perform(
        async move {
            desktop_linux::open_paths_with(paths, launch, default_for, &terminal)
                .await
                .map_err(|error| error.to_string())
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
            let theme = desktop_linux::icon_theme_name().await;
            let files = tokio::task::spawn_blocking(move || {
                icons
                    .into_iter()
                    .filter_map(|(desktop_id, icon)| {
                        let file = desktop_linux::application_icon_file(
                            &icon,
                            theme.as_deref(),
                            ICON_PIXELS,
                        )?;
                        Some((desktop_id, file))
                    })
                    .collect::<Vec<_>>()
            })
            .await
            .unwrap_or_default();
            stream::iter(files)
                .map(|(desktop_id, file)| async move {
                    Some((desktop_id, icon_image(&file, ICON_PIXELS).await?))
                })
                .buffer_unordered(ICON_DECODES_AT_ONCE)
                .filter_map(std::future::ready)
                .collect::<Vec<_>>()
                .await
        },
        move |icons| Message::OpenWith(OpenWithMessage::IconsLoaded(request, icons)),
    )
}

/// 解不了的（见 [`application_icons_command`]）没有。
pub(super) async fn icon_image(file: &Path, pixels: u16) -> Option<tondo::Image> {
    let pool = DecoderPool::shared();
    let source = SourceFile::open(file).ok()?;
    let is_svg = file
        .extension()
        .is_some_and(|extension| extension == "svg" || extension == "svgz");
    let decoded = if is_svg {
        pool.svg_thumbnail(&source, pixels.into()).await.ok()?
    } else {
        let bound = DecodeBound::within(pixels.into(), pixels.into());
        match pool
            .decode_image(&source, RasterSource::Picture, bound)
            .await
            .ok()?
        {
            BuiltinOutcome::Done(decoded) => decoded.pixels,
            BuiltinOutcome::NeedsFfmpeg { .. } => return None,
        }
    };
    let (width, height) = (decoded.width(), decoded.height());
    let icon = tondo::Image::from_rgba(width, height, decoded.into_bytes().into());
    Some(icon.expect("像素是照这个宽高解出来的"))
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
