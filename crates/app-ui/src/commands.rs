use file_operations::file_error_text;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use bennu_state::{
    BrowserSessionStore, FolderDisplayChange, FolderDisplayStore, StateDatabase,
    StoredFolderDisplay, StoredWindowSize, UserSettingsStore, WindowSizeStore,
};
use bennu_subprocess::outside_window_command;
use bennu_tondo::launch_errors::{open_error_text, url_open_error_text};
use desktop_linux::{
    installed_terminals, open_terminal_at_directory, open_url, LaunchContext, TerminalChoice,
};
use file_core::{
    create_file_with_contents_at_available_name, scan_trash_with_cancellation, ScanOptions,
};
use crate::task::{launching, Task};

use tokio_util::sync::CancellationToken;

use crate::app::archive_member_password::ArchiveMemberPasswordAction;
use crate::app::programs::ProgramMessage;
use crate::config;
use crate::model::{
    AddressSuggestionRequest, DirectoryEntrySnapshot, FolderDisplayMessage, LoadedStateDatabase,
    LoadedTrash, Message, SidebarLocation, StartupEnvironment, StartupSessionPlanRequest,
    TrashRefreshRequest,
};
use crate::startup_trace;
use crate::store_error_text::store_error_text;
use crate::thumbnail_cache::{
    ThumbnailLoadOutcome, ThumbnailLoadPolicy, ThumbnailLoadResult, ThumbnailWork,
};
use bennu_sidebar::{home_sidebar_location, sidebar_locations};

mod archive_creation;
mod article_links;
pub(crate) use archive_creation::check_archive_target_command;
pub(crate) use article_links::open_article_link;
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
use file_chooser::choose_picture;
pub(crate) use file_chooser::{choose_directory, choose_file};
mod icon_catalog;
pub(crate) use icon_catalog::{choose_icon_picture, list_icons};
mod launcher;
pub(crate) use launcher::{read_launcher, save_launcher};
mod open_with;
pub(crate) use open_with::{
    application_icons_command, choose_program_command, open_or_offer_to_run,
    open_with_default_program, open_with_launch_command, open_with_listing_command,
    other_applications_command, plan_default_openings,
};
mod run_program;
pub(crate) use run_program::{run_file_command, run_offered_program_command, OfferedProgram};
mod directory_loading;
pub(crate) use directory_loading::{load_directory_command, load_expanded_directory_command};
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
    busiest_directories_command, configure_search_paths_command, ensure_search_service_command,
    read_directory_fallback_preferences, search_path_configuration_command,
    search_path_directory_chooser_command, search_service_status_command,
};
pub(crate) use search_service_recovery::search_service_recovery_command;
mod sidebar_devices;
pub(crate) use sidebar_devices::{
    encrypted_unlock_command, sidebar_device_action_command, sidebar_devices_command,
};
mod transfer_conflicts;
pub(crate) use transfer_conflicts::{
    expand_transfer_conflict_merges_command, transfers_in_conflict,
};
mod startup_paths;
#[cfg(test)]
pub(crate) use startup_paths::classify_startup_session;
pub(crate) use startup_paths::{
    startup_directory_validation_command, startup_session_plan_command,
};

pub(crate) fn startup_environment_command() -> Task<Message> {
    Task::perform(
        startup_environment_with(load_startup_settings),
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

/// 窗口 `window_key` 记住的大小，在后台读库。读不了（没有库、库坏了）当没记过：开窗口照默认大小，不报错。
pub(crate) async fn read_window_sizes(
    store: Option<WindowSizeStore>,
    window_key: &'static str,
) -> Vec<StoredWindowSize> {
    let Some(store) = store else {
        return Vec::new();
    };
    let read = tokio::task::spawn_blocking(move || store.read(window_key)).await;
    match read {
        Ok(Ok(remembered)) => remembered,
        Ok(Err(error)) => {
            tracing::warn!(%error, window_key, "could not read remembered window sizes");
            Vec::new()
        }
        Err(error) => {
            tracing::warn!(%error, window_key, "could not read remembered window sizes");
            Vec::new()
        }
    }
}

/// 记下窗口 `window_key` 在一块屏幕上的大小（后台写库）。
pub(crate) fn save_window_size_command(
    store: WindowSizeStore,
    window_key: &'static str,
    remembered: StoredWindowSize,
) -> Task<Message> {
    Task::perform(
        async move {
            tokio::task::spawn_blocking(move || store.write(window_key, remembered))
                .await
                .map_err(|error| error.to_string())?
                .map_err(store_error_text)
        },
        Message::SettingsWindowSizeSaved,
    )
}

pub(crate) fn save_folder_displays_command(
    store: FolderDisplayStore,
    changes: Vec<FolderDisplayChange>,
) -> Task<Message> {
    Task::perform(
        async move {
            tokio::task::spawn_blocking(move || store.apply(&changes))
                .await
                .map_err(|error| error.to_string())?
                .map_err(store_error_text)
        },
        |outcome| Message::FolderDisplay(FolderDisplayMessage::Saved(outcome)),
    )
}

pub(crate) fn read_folder_displays_command(store: FolderDisplayStore) -> Task<Message> {
    Task::perform(
        async move {
            tokio::task::spawn_blocking(move || store.read())
                .await
                .map_err(|error| error.to_string())?
                .map_err(store_error_text)
        },
        |read| Message::FolderDisplay(FolderDisplayMessage::StoredRead(read)),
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
    request: TrashRefreshRequest,
    options: ScanOptions,
    shown: Option<DirectoryEntrySnapshot>,
) -> Task<Message> {
    let TrashRefreshRequest {
        generation,
        cancellation,
    } = request;
    Task::perform(load_trash(options, cancellation, shown), move |loaded| {
        Message::TrashLoaded(generation, loaded)
    })
}

pub(crate) fn check_trash_for_emptying_command() -> Task<Message> {
    Task::perform(file_core::trash_has_entries(), |has_entries| {
        Message::TrashCheckedForEmptying(
            has_entries.map_err(|error| file_operations::file_error_text(&error)),
        )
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

/// 每张缩略图一个任务，做完一张回来一张（见 `FileBrowser::accept_thumbnail`）。
pub(crate) fn thumbnail_commands(cache_dir: PathBuf, works: Vec<ThumbnailWork>) -> Task<Message> {
    Task::batch(works.into_iter().map(|work| {
        Task::perform(
            load_thumbnail(cache_dir.clone(), work),
            Message::ThumbnailLoaded,
        )
    }))
}

pub(crate) const REPOSITORY_URL: &str = "https://github.com/nsjsv/Bennu";

/// 「关于」里的链接（仓库、新版本的发布页），交给系统默认浏览器。
pub(crate) fn open_web_page_command(address: String) -> Task<Message> {
    launching(
        async move |token| {
            open_url(&address, token.as_deref())
                .await
                .map_err(|error| url_open_error_text(&error))
        },
        Message::WebPageOpened,
    )
}

pub(crate) fn open_file_command(path: PathBuf, terminal: TerminalChoice) -> Task<Message> {
    // 包内成员：先物化为临时文件再交给系统打开；虚拟路径本身
    // 对外部程序无意义。
    if file_core::archive_path_identity(&path) == file_core::ArchivePathIdentity::InsideArchive {
        let opened_path = path.clone();
        return launching(
            async move |activation_token| {
                let context = LaunchContext {
                    terminal,
                    activation_token,
                };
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
                    Ok(materialized) => MemberOpenOutcome::Opened(
                        open_with_default_program(materialized, &context).await,
                    ),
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
                    Err(error) => MemberOpenOutcome::Opened(Err(file_error_text(&error))),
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
    launching(
        async move |activation_token| {
            let context = LaunchContext {
                terminal,
                activation_token,
            };
            match open_web_link_file(&path, &context).await {
                Some(opened) => opened.map(|()| None),
                None => open_or_offer_to_run(path, &context).await,
            }
        },
        move |opened| match opened {
            Ok(Some(program)) => Message::Program(ProgramMessage::Offered(program)),
            Ok(None) => Message::OpenFileFinished(opened_path, Ok(())),
            Err(error) => Message::OpenFileFinished(opened_path, Err(error)),
        },
    )
}

/// 打开用户的文件的副本（以管理员身份看的文件）：是程序也不问要不要运行，那不是用户的那个文件。
pub(crate) fn open_file_copy_command(copy: PathBuf, terminal: TerminalChoice) -> Task<Message> {
    let opened_path = copy.clone();
    launching(
        async move |activation_token| {
            let context = LaunchContext {
                terminal,
                activation_token,
            };
            match open_web_link_file(&copy, &context).await {
                Some(opened) => opened,
                None => open_with_default_program(copy, &context).await,
            }
        },
        move |result| Message::OpenFileFinished(opened_path, result),
    )
}

/// 正在预览的视频交给默认程序，从预览停下的 `position` 接着放（见 `desktop_linux::open_video_from`）。
pub(crate) fn open_video_from_command(
    path: PathBuf,
    position: Duration,
    terminal: TerminalChoice,
) -> Task<Message> {
    let opened_path = path.clone();
    launching(
        async move |activation_token| {
            let context = LaunchContext {
                terminal,
                activation_token,
            };
            open_with::open_video_with_default_program(path, position, &context).await
        },
        move |result| Message::OpenFileFinished(opened_path.clone(), result),
    )
}

/// 拖网址存成的链接文件：把网址交给浏览器，不让 .desktop 的默认程序去处理它。别的文件是 `None`。
async fn open_web_link_file(path: &Path, context: &LaunchContext) -> Option<Result<(), String>> {
    let url = web_link_file(path).await?;
    let opened = open_url(&url, context.activation_token.as_deref()).await;
    Some(opened.map_err(|error| url_open_error_text(&error)))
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

pub(crate) fn installed_terminals_command() -> Task<Message> {
    Task::perform(
        installed_terminals(bennu_localization::current_language().locale_tags()),
        Message::InstalledTerminalsRead,
    )
}

pub(crate) fn open_terminal_command(directory: PathBuf, terminal: TerminalChoice) -> Task<Message> {
    launching(
        async move |activation_token| {
            let context = LaunchContext {
                terminal,
                activation_token,
            };
            open_terminal_at_directory(directory, &context)
                .await
                .map_err(|error| open_error_text(&error))
        },
        Message::OpenTerminalFinished,
    )
}

/// 另开一个窗口（`bennu --new-window 文件夹`）。窗口是独立进程，丢掉句柄后由 tokio 回收。
pub(crate) fn open_new_window_command(directory: PathBuf) -> Task<Message> {
    launching(
        async move |token| {
            let spawned = std::env::current_exe().and_then(|executable| {
                tokio::process::Command::from(outside_window_command(executable, token.as_deref()))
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

/// `path` 是首选路径；被占用时 file-core 原子创建并续编号。
pub(crate) fn create_clipboard_file_command(path: PathBuf, contents: Vec<u8>) -> Task<Message> {
    Task::perform(
        async move {
            create_file_with_contents_at_available_name(path, contents)
                .await
                .map_err(|error| file_operations::file_error_text(&error))
        },
        Message::ClipboardFileCreated,
    )
}

async fn load_trash(
    options: ScanOptions,
    cancellation: CancellationToken,
    shown: Option<DirectoryEntrySnapshot>,
) -> Result<LoadedTrash, String> {
    let scan = scan_trash_with_cancellation(options, cancellation)
        .await
        .map_err(|error| file_operations::file_error_text(&error))?;
    Ok(LoadedTrash::build(scan, shown.as_ref()))
}

/// 启动时只有这一步依赖读设置；它出问题不牵连主目录、数据库位置等真值。
struct LoadedStartupSettings {
    user_config: config::UserConfig,
    folder_displays: Result<Vec<StoredFolderDisplay>, String>,
    settings_recoveries: Vec<config::SettingsRecovery>,
}

fn load_startup_settings() -> LoadedStartupSettings {
    // 设置里选了哪种语言要读了才知道；读不出时为什么也要有句话，先照系统的说。
    bennu_localization::set_current_language(bennu_localization::detect_system_language());
    let loaded_app_config = config::load_and_repair_app_config();
    startup_trace::mark_once("startup_app_config_loaded");
    let replaced_database =
        config::replace_damaged_state_database(&config::default_state_database_path());
    let loaded_user_config = config::load_user_config_for_app_config(loaded_app_config.config);
    startup_trace::mark_once("startup_user_config_loaded");
    LoadedStartupSettings {
        user_config: loaded_user_config.config,
        folder_displays: read_startup_folder_displays(),
        settings_recoveries: loaded_app_config
            .recovery
            .into_iter()
            .chain(replaced_database)
            .chain(loaded_user_config.recovery)
            .collect(),
    }
}

fn read_startup_folder_displays() -> Result<Vec<StoredFolderDisplay>, String> {
    StateDatabase::open(config::default_state_database_path())
        .and_then(|database| FolderDisplayStore::from(database).read())
        .map_err(store_error_text)
}

async fn startup_environment_with(
    load_settings: impl FnOnce() -> LoadedStartupSettings + Send + 'static,
) -> StartupEnvironment {
    startup_trace::mark_once("startup_environment_started");
    let settings = tokio::task::spawn_blocking(load_settings)
        .await
        .unwrap_or_else(|error| settings_after_load_crash(&error.to_string()));
    StartupEnvironment {
        home: file_core::app_dirs::home_dir(),
        system_language: bennu_localization::detect_system_language(),
        user_config: settings.user_config,
        folder_displays: settings.folder_displays,
        settings_recoveries: settings.settings_recoveries,
        state_database_path: config::default_state_database_path(),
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
        folder_displays: Ok(Vec::new()),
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
    store_outcome.map_err(store_error_text)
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
    .map_err(store_error_text)
}

async fn load_thumbnail(cache_dir: PathBuf, work: ThumbnailWork) -> ThumbnailLoadOutcome {
    let result = match work.load_policy {
        ThumbnailLoadPolicy::LoadOrGenerate => {
            match thumbnails::load_or_generate_thumbnail(cache_dir, work.request.clone()).await {
                Ok(thumbnail) => ThumbnailLoadResult::Ready(thumbnail),
                Err(error) => ThumbnailLoadResult::Failed(error.to_string()),
            }
        }
        ThumbnailLoadPolicy::CacheOnly => {
            match thumbnails::load_cached_thumbnail(cache_dir, work.request.clone()).await {
                Ok(Some(thumbnail)) => ThumbnailLoadResult::Ready(thumbnail),
                Ok(None) => ThumbnailLoadResult::CacheMiss,
                Err(error) => ThumbnailLoadResult::Failed(error.to_string()),
            }
        }
    };
    ThumbnailLoadOutcome { work, result }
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
mod startup_environment_tests {
    use super::*;

    #[tokio::test]
    async fn a_crashed_settings_load_keeps_real_paths_and_blocks_saving() {
        let environment = startup_environment_with(|| panic!("settings loader bug")).await;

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
