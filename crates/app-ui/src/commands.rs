use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use bennu_state::{BrowserSessionStore, StateDatabase, UserSettingsStore};
use desktop_linux::{
    installed_terminals, open_path_with_application, open_path_with_terminal_emulator,
    open_terminal_at_directory, open_url, open_video_from, open_with_applications,
    read_desktop_clipboard, write_file_clipboard, FileClipboardSelection, OpenWithLaunchMode,
    TerminalChoice,
};
use file_core::{
    check_transfer_conflicts as check_core_transfer_conflicts,
    create_file_with_contents_at_available_name, scan_trash_with_cancellation, ScanOptions,
    TransferConflictCheck, TransferConflictItem, TransferConflictStrategy, TrashScan,
};
use iced::Task;

use tokio_util::sync::CancellationToken;

use crate::app::archive_member_password::ArchiveMemberPasswordAction;
use crate::config;
use crate::model::{
    AddressSuggestionRequest, LandingFolder, LoadedStateDatabase, Message, PendingOperation,
    SidebarLocation, StartupEnvironment, StartupSessionPlanRequest, TransferConflictMode,
};
use crate::startup_rendering::{StartupRenderingEnvironment, StartupRenderingEnvironmentStatus};
use crate::startup_trace;
use crate::thumbnail_cache::{
    ThumbnailLoadOutcome, ThumbnailLoadPolicy, ThumbnailLoadResult, ThumbnailWork,
};
use bennu_sidebar::{home_sidebar_location, sidebar_locations};
use file_operations::QueuedTransfer;

mod archive_creation;
pub(crate) use archive_creation::check_archive_target_command;
mod application_logs;
pub(crate) use application_logs::application_logs_command;
mod application_shutdown;
pub(crate) use application_shutdown::commit_application_shutdown_command;
mod archive_extraction;
pub(crate) use archive_extraction::{
    inspect_archive_command, open_archive_member_with_password_command, MemberOpenOutcome,
};
mod browser_session;
mod config_persistence;
pub(crate) use config_persistence::{save_app_config_command, save_user_preferences_command};
mod file_chooser;
pub(crate) use file_chooser::{choose_directory, choose_picture};
mod directory_loading;
pub(crate) use directory_loading::{
    load_directory_command, load_expanded_directory_command, reload_directory_command,
    reload_expanded_directory_command,
};
mod directory_metadata;
mod listing_resort;
pub(crate) use directory_metadata::{
    load_directory_metadata_command, ListingScope, MetadataTargets,
};
#[cfg(test)]
pub(crate) use listing_resort::resorted_listing;
pub(crate) use listing_resort::{resort_listing_command, ResortedListing};
mod file_operation_driver;
pub(crate) use file_operation_driver::file_operation_driver_task;
mod desktop_notifications;
pub(crate) use desktop_notifications::publish_desktop_notification_command;
mod list_directory_summary;
pub(crate) use list_directory_summary::load_list_directory_summary_command;
mod network_connections;
pub(crate) use network_connections::{
    network_address_mount_command, network_connection_credentials_clear_command,
    network_connection_credentials_lookup_command, network_connection_credentials_store_command,
    network_connection_mount_command, network_connection_unmount_command,
    network_location_unmount_command, network_mount_states_command,
};
mod preview;
pub(crate) use preview::{image_preview_dimensions_command, original_image_preview_command};
mod properties;
pub(crate) use properties::{
    apply_file_properties_permissions_to_enclosed_items_command, file_properties_command,
    info_panel_command, set_file_properties_permissions_command, FilePropertiesPermissionTargets,
};
mod search;
pub(crate) use search::{
    directory_fallback_search_command, search_command, search_once,
    search_with_scope_root_check_command,
};
mod search_index_switch;
pub(crate) use search_index_switch::turn_off_search_index_command;
mod search_service;
mod search_service_endpoint;
mod search_service_recovery;
mod search_service_systemd;
pub(crate) use search_service::{
    configure_search_paths_command, ensure_search_service_command,
    read_directory_fallback_preferences, search_path_configuration_command,
    search_path_directory_chooser_command, search_service_status_command,
};
pub(crate) use search_service_recovery::search_service_recovery_command;
mod sidebar_devices;
pub(crate) use sidebar_devices::{
    encrypted_unlock_command, sidebar_device_action_command, sidebar_devices_command,
};
mod startup_paths;
#[cfg(test)]
pub(crate) use startup_paths::classify_startup_session;
pub(crate) use startup_paths::{
    startup_directory_validation_command, startup_session_plan_command,
};
mod wayland_dnd;
pub(crate) use wayland_dnd::wayland_dnd_window_handle_command;
mod x11_dnd;
pub(crate) use x11_dnd::x11_dnd_window_handle_command;

pub(crate) fn startup_environment_command(
    startup_rendering_environment: StartupRenderingEnvironment,
) -> Task<Message> {
    Task::perform(
        load_startup_environment(startup_rendering_environment),
        |startup_environment| Message::StartupEnvironmentLoaded(Box::new(startup_environment)),
    )
}

pub(crate) fn sidebar_locations_command(
    home: PathBuf,
    configured_favorites: Option<Vec<config::SidebarFavoriteConfig>>,
) -> Task<Message> {
    Task::perform(
        load_sidebar_locations(home, configured_favorites),
        Message::SidebarLocationsLoaded,
    )
}

pub(crate) fn state_database_command(
    path: PathBuf,
    startup_session_request: Option<StartupSessionPlanRequest>,
) -> Task<Message> {
    Task::perform(
        load_state_database(path, startup_session_request),
        Message::StateDatabaseLoaded,
    )
}

pub(crate) fn save_column_width_overrides_command(
    settings_store: UserSettingsStore,
    column_width_overrides: HashMap<usize, f32>,
    reference_content_width: Option<f32>,
) -> Task<Message> {
    Task::perform(
        persist_column_width_overrides(
            settings_store,
            column_width_overrides,
            reference_content_width,
        ),
        Message::ColumnWidthOverrideSaved,
    )
}

pub(crate) fn save_browser_session_command(
    session_store: BrowserSessionStore,
    snapshot: crate::model::BrowserSessionSnapshot,
) -> Task<Message> {
    Task::perform(
        browser_session::persist_browser_session(session_store, snapshot),
        Message::BrowserSessionSaved,
    )
}

pub(crate) fn load_trash_command(
    generation: u64,
    options: ScanOptions,
    cancellation: CancellationToken,
) -> Task<Message> {
    Task::perform(load_trash(options, cancellation), move |scan| {
        Message::TrashLoaded(generation, scan)
    })
}

pub(crate) fn path_suggestions_command(request: AddressSuggestionRequest) -> Task<Message> {
    let issued_request = request.clone();
    Task::perform(
        bennu_theme::address_bar::load_path_suggestions(
            request.draft,
            request.current_dir,
            file_core::app_dirs::home_dir(),
        ),
        move |suggestions| Message::AddressSuggestionsLoaded(issued_request.clone(), suggestions),
    )
}

pub(crate) fn thumbnail_batch_command(
    cache_dir: PathBuf,
    works: Vec<ThumbnailWork>,
) -> Task<Message> {
    Task::perform(
        load_thumbnail_batch(cache_dir, works),
        Message::ThumbnailBatchLoaded,
    )
}

/// 关于页的开源仓库链接；点击后交给系统默认浏览器。
const ABOUT_REPOSITORY_URL: &str = "https://github.com/nsjsv/Bennu";

pub(crate) fn open_about_repository_link_command() -> Task<Message> {
    Task::perform(
        async {
            open_url(ABOUT_REPOSITORY_URL)
                .await
                .map_err(|error| error.to_string())
        },
        Message::AboutRepositoryLinkOpened,
    )
}

pub(crate) fn open_file_command(path: PathBuf, terminal: TerminalChoice) -> Task<Message> {
    // 包内成员：先物化为临时文件再交给系统打开；虚拟路径本身
    // 对外部程序无意义。
    if file_core::archive_path_identity(&path) == file_core::ArchivePathIdentity::InsideArchive {
        let opened_path = path.clone();
        return Task::perform(
            async move {
                // FileError 在此处分类:密码类失败转弹窗请求(不再落进
                // OpenFileFinished 的字符串错误里,否则无法再识别);其余
                // 错误照旧走原路径。首次物化不带密码,弹窗提交后才带密码
                // 重试。
                match file_core::materialize_archive_member_for_open(
                    &path,
                    None,
                    CancellationToken::new(),
                )
                .await
                {
                    Ok(materialized) => {
                        let outcome = open_path_with_terminal_emulator(materialized, &terminal)
                            .await
                            .map_err(|error| error.to_string());
                        MemberOpenOutcome::Opened(outcome)
                    }
                    Err(file_core::FileError::ArchivePasswordRequired { .. }) => {
                        MemberOpenOutcome::PasswordRequired {
                            invalid_retry: false,
                        }
                    }
                    Err(file_core::FileError::ArchiveInvalidPassword { .. }) => {
                        MemberOpenOutcome::PasswordRequired {
                            invalid_retry: true,
                        }
                    }
                    Err(error) => MemberOpenOutcome::Opened(Err(error.to_string())),
                }
            },
            move |outcome| match outcome {
                MemberOpenOutcome::Opened(result) => Message::OpenFileFinished(opened_path, result),
                MemberOpenOutcome::PasswordRequired { invalid_retry } => {
                    Message::ArchiveMemberPasswordRequested {
                        action: ArchiveMemberPasswordAction::Open { path: opened_path },
                        invalid_retry,
                    }
                }
            },
        );
    }

    let opened_path = path.clone();
    Task::perform(
        async move {
            // 拖网址存成的链接文件：把网址交给浏览器，不让 .desktop 的默认程序去处理它。
            if let Some(url) = web_link_file(&path).await {
                return open_url(&url).await.map_err(|error| error.to_string());
            }
            open_path_with_terminal_emulator(path, &terminal)
                .await
                .map_err(|error| error.to_string())
        },
        move |result| Message::OpenFileFinished(opened_path.clone(), result),
    )
}

/// 正在预览的视频交给默认程序，从预览停下的 `position` 接着放（见 `desktop_linux::open_video_from`）。
pub(crate) fn open_video_from_command(
    path: PathBuf,
    position: Duration,
    terminal: TerminalChoice,
) -> Task<Message> {
    let opened_path = path.clone();
    Task::perform(
        async move {
            open_video_from(path, position, &terminal)
                .await
                .map_err(|error| error.to_string())
        },
        move |result| Message::OpenFileFinished(opened_path.clone(), result),
    )
}

/// 链接文件里的网址（见 `desktop_linux::web_link_of_desktop_entry`）；别的文件、太大的不算。
async fn web_link_file(path: &Path) -> Option<String> {
    const MAX_LINK_FILE_BYTES: u64 = 64 * 1024;
    if path.extension().and_then(|extension| extension.to_str()) != Some("desktop") {
        return None;
    }
    let metadata = tokio::fs::metadata(path).await.ok()?;
    if !metadata.is_file() || metadata.len() > MAX_LINK_FILE_BYTES {
        return None;
    }
    let text = tokio::fs::read_to_string(path).await.ok()?;
    desktop_linux::web_link_of_desktop_entry(&text)
}

pub(crate) fn open_with_applications_command(path: PathBuf) -> Task<Message> {
    let requested_path = path.clone();
    Task::perform(
        async move {
            open_with_applications(path, bennu_localization::current_language().locale_tags())
                .await
                .map_err(|error| error.to_string())
        },
        move |applications| {
            Message::OpenWithApplicationsLoaded(requested_path.clone(), applications)
        },
    )
}

pub(crate) fn open_with_application_command(
    path: PathBuf,
    desktop_id: String,
    launch_mode: OpenWithLaunchMode,
) -> Task<Message> {
    Task::perform(
        async move {
            open_path_with_application(path, desktop_id, launch_mode)
                .await
                .map_err(|error| error.to_string())
        },
        Message::OpenWithApplicationFinished,
    )
}

pub(crate) fn installed_terminals_command() -> Task<Message> {
    Task::perform(
        installed_terminals(bennu_localization::current_language().locale_tags()),
        Message::InstalledTerminalsRead,
    )
}

pub(crate) fn open_terminal_command(directory: PathBuf, terminal: TerminalChoice) -> Task<Message> {
    Task::perform(
        async move {
            open_terminal_at_directory(directory, &terminal)
                .await
                .map_err(|error| error.to_string())
        },
        Message::OpenTerminalFinished,
    )
}

/// 另开一个窗口（`bennu --new-window 文件夹`）。窗口是独立进程，丢掉句柄后由 tokio 回收。
pub(crate) fn open_new_window_command(directory: PathBuf) -> Task<Message> {
    Task::perform(
        async move {
            let spawned = std::env::current_exe().and_then(|executable| {
                tokio::process::Command::new(executable)
                    .arg("--new-window")
                    .arg("--")
                    .arg(&directory)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn()
            });
            spawned
                .map(drop)
                .map_err(|error| tr!("Could not open a new window: %1", error.to_string()))
        },
        Message::NewWindowOpenFinished,
    )
}

pub(crate) fn write_file_clipboard_command(selection: FileClipboardSelection) -> Task<Message> {
    Task::perform(
        async move {
            write_file_clipboard(selection)
                .await
                .map_err(|error| error.to_string())
        },
        Message::FileClipboardWriteFinished,
    )
}

pub(crate) fn read_desktop_clipboard_command(
    paste_target: LandingFolder,
    fallback_operation: Option<PendingOperation>,
) -> Task<Message> {
    let issued_target = paste_target;
    let issued_fallback = fallback_operation.clone();
    Task::perform(
        async move {
            read_desktop_clipboard()
                .await
                .map_err(|error| error.to_string())
        },
        move |content| Message::DesktopClipboardReadFinished {
            paste_target: issued_target.clone(),
            fallback_operation: issued_fallback.clone(),
            content,
        },
    )
}

/// `path` 是首选路径；被占用时 file-core 原子创建并续编号。
pub(crate) fn create_clipboard_file_command(path: PathBuf, contents: Vec<u8>) -> Task<Message> {
    Task::perform(
        async move {
            create_file_with_contents_at_available_name(path, contents)
                .await
                .map_err(|error| error.to_string())
        },
        Message::ClipboardFileCreated,
    )
}

/// 两头都是自己的按路径查，有一头以管理员身份的经 GVfs 查。
pub(crate) fn check_transfer_conflicts_command(
    mode: TransferConflictMode,
    access: file_operations::TransferAccess,
    transfers: Vec<QueuedTransfer>,
) -> Task<Message> {
    let issued_transfers = transfers.clone();
    Task::perform(
        async move {
            if access.is_own() {
                check_transfer_conflicts(&transfers).await
            } else {
                file_operations::check_administrator_transfer_conflicts(&transfers, access).await
            }
        },
        move |conflicts| Message::TransferConflictsChecked {
            mode,
            access,
            transfers: issued_transfers.clone(),
            conflicts,
        },
    )
}

pub(crate) fn expand_transfer_conflict_merges_command(
    mode: TransferConflictMode,
    merge_pairs: Vec<(PathBuf, PathBuf)>,
    remaining_transfers: Vec<QueuedTransfer>,
    remaining_conflicts: Vec<TransferConflictItem>,
) -> Task<Message> {
    Task::perform(
        expand_transfer_conflict_merges(merge_pairs, remaining_transfers, remaining_conflicts),
        move |expansion| Message::TransferConflictMergesExpanded { mode, expansion },
    )
}

/// 把每个合并对(source 目录 → target 目录)展开成「子项 → target/子项」传输,
/// 只对新子项做冲突检查:剩余传输的冲突状态已在对话框里逐项敲定,不能重查。
/// 子项按名字顺序问(目录读出来的顺序随文件系统,tmpfs 正好倒着);子项的冲突接着
/// 被合并的文件夹问,再问 `conflicts` 里剩下的。
async fn expand_transfer_conflict_merges(
    merge_pairs: Vec<(PathBuf, PathBuf)>,
    mut transfers: Vec<QueuedTransfer>,
    conflicts: Vec<TransferConflictItem>,
) -> Result<(Vec<QueuedTransfer>, Vec<TransferConflictItem>), String> {
    let mut reserved_targets: std::collections::HashSet<PathBuf> = transfers
        .iter()
        .map(|transfer| transfer.target.clone())
        .collect();
    let mut child_transfers = Vec::new();
    for (source_directory, target_directory) in merge_pairs {
        let mut entries = tokio::fs::read_dir(&source_directory)
            .await
            .map_err(|error| error.to_string())?;
        let mut names = Vec::new();
        while let Some(entry) = entries
            .next_entry()
            .await
            .map_err(|error| error.to_string())?
        {
            names.push(entry.file_name());
        }
        names.sort_by(|left, right| file_core::compare_names(left, right));
        for name in names {
            let child_source = source_directory.join(&name);
            let child_target = target_directory.join(&name);
            let child_transfer = QueuedTransfer::new(child_source, child_target.clone());
            // 批内已有同名目标的后来者:目标不变,由引擎提交时续编号。
            child_transfers.push(if reserved_targets.insert(child_target) {
                child_transfer
            } else {
                QueuedTransfer {
                    conflict_strategy: TransferConflictStrategy::KeepBoth,
                    ..child_transfer
                }
            });
        }
    }

    let mut child_conflicts = check_transfer_conflicts(&child_transfers).await?;
    transfers.extend(child_transfers);
    child_conflicts.extend(conflicts);
    Ok((transfers, child_conflicts))
}

/// 只有还没定策略（`Fail`）的传输需要问用户；带着 `KeepBoth` 等策略入场的
/// （如原位副本）冲突时怎么办已经定了。
async fn check_transfer_conflicts(
    transfers: &[QueuedTransfer],
) -> Result<Vec<TransferConflictItem>, String> {
    let conflict_checks = transfers
        .iter()
        .filter(|transfer| transfer.conflict_strategy == TransferConflictStrategy::Fail)
        .map(|transfer| {
            TransferConflictCheck::new(transfer.source.clone(), transfer.target.clone())
        })
        .collect();
    check_core_transfer_conflicts(conflict_checks)
        .await
        .map_err(|error| error.to_string())
}

async fn load_trash(
    options: ScanOptions,
    cancellation: CancellationToken,
) -> Result<TrashScan, String> {
    scan_trash_with_cancellation(options, cancellation)
        .await
        .map_err(|error| error.to_string())
}

async fn load_startup_environment(
    startup_rendering_environment: StartupRenderingEnvironment,
) -> StartupEnvironment {
    startup_environment_with(startup_rendering_environment, load_startup_settings).await
}

/// 启动时只有这一步依赖读设置；它出问题不牵连主目录、数据库位置等真值。
struct LoadedStartupSettings {
    user_config: config::UserConfig,
    settings_recoveries: Vec<config::SettingsRecovery>,
}

fn load_startup_settings() -> LoadedStartupSettings {
    let loaded_app_config = config::load_and_repair_app_config();
    startup_trace::mark_once("startup_app_config_loaded");
    let loaded_user_config = config::load_user_config_for_app_config(loaded_app_config.config);
    startup_trace::mark_once("startup_user_config_loaded");
    LoadedStartupSettings {
        user_config: loaded_user_config.config,
        settings_recoveries: loaded_app_config
            .recovery
            .into_iter()
            .chain(loaded_user_config.recovery)
            .collect(),
    }
}

async fn startup_environment_with(
    startup_rendering_environment: StartupRenderingEnvironment,
    load_settings: impl FnOnce() -> LoadedStartupSettings + Send + 'static,
) -> StartupEnvironment {
    startup_trace::mark_once("startup_environment_started");
    let settings = tokio::task::spawn_blocking(load_settings)
        .await
        .unwrap_or_else(|error| settings_after_load_crash(&error.to_string()));
    let rendering_environment_status =
        StartupRenderingEnvironmentStatus::for_loaded_config_with_runtime(
            settings.user_config.rendering_gpu_preference,
            &startup_rendering_environment,
        );
    StartupEnvironment {
        home: file_core::app_dirs::home_dir(),
        system_language: bennu_localization::detect_system_language(),
        user_config: settings.user_config,
        settings_recoveries: settings.settings_recoveries,
        state_database_path: config::default_state_database_path(),
        rendering_environment_status,
    }
}

/// 读设置的任务崩了（程序自身的错误）：设置用默认值，两份设置都按"读不了"处理——
/// 提示一次、本次不写回，免得默认值覆盖用户原来的设置。
fn settings_after_load_crash(error: &str) -> LoadedStartupSettings {
    let log_error = crate::model::sanitized_application_log_detail(error);
    tracing::error!(
        target: "app_ui::startup",
        event = "startup_settings_load_crashed",
        error = %log_error,
        "startup settings could not be loaded; using defaults without saving"
    );
    LoadedStartupSettings {
        user_config: config::default_user_config(),
        settings_recoveries: [
            config::SettingsSource::Preferences,
            config::SettingsSource::AppConfig,
        ]
        .into_iter()
        .map(|source| config::SettingsRecovery::Unavailable {
            source,
            error: error.to_owned(),
        })
        .collect(),
    }
}

async fn load_state_database(
    path: PathBuf,
    startup_session_request: Option<StartupSessionPlanRequest>,
) -> Result<LoadedStateDatabase, String> {
    let store_outcome = tokio::task::spawn_blocking(move || {
        let database = StateDatabase::open(path)?;
        let saved_session = browser_session::read_saved_browser_session(
            &BrowserSessionStore::from(database.clone()),
        )?;
        let settings_store = UserSettingsStore::from(database.clone());
        let column_width_overrides = settings_store
            .read_column_widths()?
            .into_iter()
            .map(|(column_index, width)| {
                (column_index, config::normalize_column_width(width as f32))
            })
            .collect();
        let column_width_reference_content_width = settings_store
            .read_column_width_reference_content_width()?
            .map(|width| width as f32);
        let classified_startup_session = startup_session_request
            .map(|request| startup_paths::classify_startup_session(request, saved_session));
        Ok::<LoadedStateDatabase, bennu_state::StoreError>(LoadedStateDatabase {
            database,
            column_width_overrides,
            column_width_reference_content_width,
            classified_startup_session,
        })
    })
    .await
    .map_err(|error| error.to_string())?;
    store_outcome.map_err(|error| error.to_string())
}

async fn persist_column_width_overrides(
    settings_store: UserSettingsStore,
    column_width_overrides: HashMap<usize, f32>,
    reference_content_width: Option<f32>,
) -> Result<(), String> {
    let stored_widths = column_width_overrides
        .into_iter()
        .map(|(column_index, width)| {
            (
                column_index,
                f64::from(config::normalize_column_width(width)),
            )
        })
        .collect();
    let stored_reference = reference_content_width.map(f64::from);
    tokio::task::spawn_blocking(move || {
        settings_store.replace_column_widths(stored_widths, stored_reference)
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(|error| error.to_string())
}

async fn load_thumbnail_batch(
    cache_dir: PathBuf,
    works: Vec<ThumbnailWork>,
) -> Vec<ThumbnailLoadOutcome> {
    let mut handles = Vec::with_capacity(works.len());
    for work in works {
        let task_cache_dir = cache_dir.clone();
        let fallback_work = work.clone();
        let handle = tokio::spawn(async move {
            let outcome = match work.load_policy {
                ThumbnailLoadPolicy::LoadOrGenerate => {
                    match thumbnails::load_or_generate_thumbnail(
                        task_cache_dir,
                        work.request.clone(),
                    )
                    .await
                    {
                        Ok(thumbnail) => ThumbnailLoadResult::Ready(thumbnail),
                        Err(error) => ThumbnailLoadResult::Failed(error.to_string()),
                    }
                }
                ThumbnailLoadPolicy::CacheOnly => {
                    match thumbnails::load_cached_thumbnail(task_cache_dir, work.request.clone())
                        .await
                    {
                        Ok(Some(thumbnail)) => ThumbnailLoadResult::Ready(thumbnail),
                        Ok(None) => ThumbnailLoadResult::CacheMiss,
                        Err(error) => ThumbnailLoadResult::Failed(error.to_string()),
                    }
                }
            };
            ThumbnailLoadOutcome {
                work,
                result: outcome,
            }
        });
        handles.push((fallback_work, handle));
    }

    let mut outcomes = Vec::with_capacity(handles.len());
    for (fallback_work, handle) in handles {
        match handle.await {
            Ok(outcome) => outcomes.push(outcome),
            Err(error) => outcomes.push(ThumbnailLoadOutcome {
                work: fallback_work,
                result: ThumbnailLoadResult::Failed(format!("thumbnail task failed: {error}")),
            }),
        }
    }
    outcomes
}

async fn load_sidebar_locations(
    home: PathBuf,
    configured_favorites: Option<Vec<config::SidebarFavoriteConfig>>,
) -> Vec<SidebarLocation> {
    let fallback_home = home.clone();
    let locations = tokio::task::spawn_blocking(move || {
        sidebar_locations(&home, configured_favorites.as_deref())
    })
    .await
    .unwrap_or_else(|_| vec![home_sidebar_location(&fallback_home)]);
    startup_trace::mark_once("sidebar_locations_loaded");
    locations
}

#[cfg(test)]
mod transfer_conflict_check_tests;

#[cfg(test)]
mod startup_environment_tests {
    use super::*;
    use crate::startup_rendering::StartupRenderingBackend;

    #[tokio::test]
    async fn a_crashed_settings_load_keeps_real_paths_and_blocks_saving() {
        let environment = startup_environment_with(
            StartupRenderingEnvironment::fast_default(StartupRenderingBackend::Vulkan),
            || panic!("settings loader bug"),
        )
        .await;

        assert_eq!(environment.home, file_core::app_dirs::home_dir());
        assert_eq!(
            environment.state_database_path,
            config::default_state_database_path()
        );
        assert!(!environment.state_database_path.as_os_str().is_empty());
        let sources: Vec<_> = environment
            .settings_recoveries
            .iter()
            .filter_map(config::SettingsRecovery::blocked_source)
            .collect();
        assert_eq!(
            sources,
            vec![
                config::SettingsSource::Preferences,
                config::SettingsSource::AppConfig
            ]
        );
        assert!(environment.settings_recoveries.iter().all(|recovery| matches!(
            recovery,
            config::SettingsRecovery::Unavailable { error, .. } if error.contains("settings loader bug")
        )));
        assert_eq!(
            environment.user_config.startup_custom_directory,
            config::default_user_config().startup_custom_directory
        );
    }
}

#[cfg(test)]
mod merge_expansion_tests {
    use std::path::Path;

    use super::*;

    /// read_dir 顺序不稳定,按集合比较子项传输。
    fn contains_transfer(transfers: &[QueuedTransfer], source: &Path, target: &Path) -> bool {
        transfers
            .iter()
            .any(|transfer| transfer.source == source && transfer.target == target)
    }

    #[tokio::test]
    async fn merge_expansion_transfers_children_without_new_conflicts() {
        let workspace = tempfile::tempdir().unwrap();
        let source = workspace.path().join("source");
        let target = workspace.path().join("target");
        std::fs::create_dir_all(source.join("nested")).unwrap();
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(source.join("report.txt"), b"report").unwrap();
        std::fs::write(source.join("nested").join("child.txt"), b"child").unwrap();

        let (transfers, conflicts) = expand_transfer_conflict_merges(
            vec![(source.clone(), target.clone())],
            Vec::new(),
            Vec::new(),
        )
        .await
        .unwrap();

        // 目标目录为空:子项全部照原名落位,不产生新冲突。
        assert!(conflicts.is_empty());
        assert_eq!(transfers.len(), 2);
        assert!(contains_transfer(
            &transfers,
            &source.join("report.txt"),
            &target.join("report.txt")
        ));
        assert!(contains_transfer(
            &transfers,
            &source.join("nested"),
            &target.join("nested")
        ));
    }

    #[tokio::test]
    async fn merge_expansion_reflags_same_named_children_as_new_conflicts() {
        let workspace = tempfile::tempdir().unwrap();
        let source = workspace.path().join("source");
        let target = workspace.path().join("target");
        std::fs::create_dir_all(source.join("nested")).unwrap();
        std::fs::create_dir_all(target.join("nested")).unwrap();
        std::fs::write(source.join("nested").join("inner.txt"), b"inner").unwrap();
        std::fs::write(source.join("dup.txt"), b"source content").unwrap();
        std::fs::write(target.join("dup.txt"), b"target content").unwrap();

        let (transfers, conflicts) = expand_transfer_conflict_merges(
            vec![(source.clone(), target.clone())],
            Vec::new(),
            Vec::new(),
        )
        .await
        .unwrap();

        assert_eq!(transfers.len(), 2);
        // 嵌套同名目录再次进冲突清单且仍可合并,逐层推进;
        // 同名文件不可合并,留在对话框里按替换/保留两者裁决。
        let nested_conflict = conflicts
            .iter()
            .find(|conflict| conflict.source == source.join("nested"))
            .unwrap();
        assert_eq!(nested_conflict.target, target.join("nested"));
        assert!(nested_conflict.can_merge());
        let file_conflict = conflicts
            .iter()
            .find(|conflict| conflict.source == source.join("dup.txt"))
            .unwrap();
        assert!(!file_conflict.can_merge());
        assert_eq!(
            file_conflict.source_metadata.len,
            "source content".len() as u64
        );
    }

    #[tokio::test]
    async fn merged_children_are_asked_by_name_before_the_remaining_conflicts() {
        let workspace = tempfile::tempdir().unwrap();
        let source = workspace.path().join("source");
        let target = workspace.path().join("target");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir_all(&target).unwrap();
        // 建的顺序和名字顺序相反：tmpfs 读出来就是倒着的。
        for name in ["第10集.txt", "第2集.txt", "b.txt", "a.txt"] {
            std::fs::write(source.join(name), b"source").unwrap();
            std::fs::write(target.join(name), b"target").unwrap();
        }
        let remaining = TransferConflictItem {
            source: workspace.path().join("other/z.txt"),
            target: workspace.path().join("elsewhere/z.txt"),
            source_metadata: file_core::TransferConflictMetadata {
                is_directory: false,
                len: 1,
                modified: None,
            },
            target_metadata: file_core::TransferConflictMetadata {
                is_directory: false,
                len: 1,
                modified: None,
            },
        };

        let (_, conflicts) = expand_transfer_conflict_merges(
            vec![(source.clone(), target.clone())],
            Vec::new(),
            vec![remaining.clone()],
        )
        .await
        .unwrap();

        let asked = conflicts
            .iter()
            .map(|conflict| conflict.source.clone())
            .collect::<Vec<_>>();
        assert_eq!(
            asked,
            [
                source.join("a.txt"),
                source.join("b.txt"),
                source.join("第2集.txt"),
                source.join("第10集.txt"),
                remaining.source,
            ]
        );
    }
}
