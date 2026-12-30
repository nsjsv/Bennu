// 当前 finish phase 只收口搜索移除遗留和验证门禁，不在这里为历史样式问题做大面积无关重构。
#![allow(
    clippy::clone_on_copy,
    clippy::cloned_ref_to_slice_refs,
    clippy::collapsible_if,
    clippy::derivable_impls,
    clippy::field_reassign_with_default,
    clippy::filter_map_bool_then,
    clippy::let_and_return,
    clippy::manual_clamp,
    clippy::manual_is_multiple_of,
    clippy::needless_option_as_deref,
    clippy::needless_return,
    clippy::nonminimal_bool,
    clippy::ptr_arg,
    clippy::redundant_pattern_matching,
    clippy::too_many_arguments,
    clippy::type_complexity,
    clippy::unnecessary_map_or,
    clippy::unnecessary_sort_by,
    clippy::unwrap_or_default,
    clippy::useless_conversion
)]

// 几乎每个视图文件都写界面文案，tr!/tr_in! 在整个 crate 里直接可用。
#[macro_use]
extern crate bennu_localization;

mod actions;
mod app;
mod app_icon;
mod batch_rename_labels;
mod command_line;
mod commands;
mod config;
mod context_menu_rows;
mod dialog_parts;
mod directory_summary;
mod directory_totals;
mod drag_grip;
mod duplicates;
mod folder_comparison;
mod folder_tree;
mod formatting;
mod icon_catalog;
mod incoming_question_view;
mod info_panel;
mod latest_release;
mod list_cell_text;
mod list_view;
mod model;
mod network_connections;
mod open_with;
mod operation_history;
mod operation_queue_display;
mod operation_queue_view;
mod regex_trouble;
mod right_dock;
mod root_groups;
mod runtime_logging;
mod search_filter_labels;
mod search_result_text;
mod selection_summary;
mod shortcuts;
mod sidebar_devices;
mod sole_process;
mod startup_probe_cache;
mod startup_rendering;
mod startup_trace;
mod store_error_text;
mod subscription;
mod super_box;
mod tag_names;
mod tags;
mod task;
mod terminal_detach;
mod terminal_panel;
mod tondo_main;
mod tondo_theme;
mod tondo_windows;
mod ui_request;
mod update_dot;
// 纯搬移：文本预览模型已下沉 bennu-preview，re-export 维持
// crate::text_preview::* 既有调用路径（model.rs 的 Message 变体、
// commands/preview.rs 的命令适配层经由本路径消费）。
mod three_column_view;
mod thumbnail_cache;
mod toolbar;
mod transfer_placeholder_view;
mod transfer_placeholders;
mod verification_view;
mod view;
mod visible_entries;

fn main() -> std::process::ExitCode {
    // 限制 glibc 的线程 arena 数量，避免预览关闭后的分配页长期滞留。
    #[cfg(target_env = "gnu")]
    let _ = unsafe { libc::mallopt(libc::M_ARENA_MAX, 1) };
    // 1 MB 以上的分配（解码中的图、缩略图像素）单独映射，用完立刻还给系统。glibc 默认的阈值
    // 会跟着释放过的大块往上调（最高 32 MB），之后几 MB 的解码缓冲都落进堆里，释放后成了碎片
    // 还不回去：3000 个文件的图标视图滚过一遍，静置时私有内存 71 MB，固定阈值后 36 MB。
    #[cfg(target_env = "gnu")]
    let _ = unsafe { libc::mallopt(libc::M_MMAP_THRESHOLD, 1 << 20) };
    // 改名迁移必须在任何状态数据库/配置读取之前执行（含窗口图标
    // 的 stored_theme_mode 读取）。
    file_core::data_dir_migration::migrate_legacy_data_dir(&file_core::app_dirs::user_data_dir());
    // 搜索路径配置与 matugen 输出在配置目录，同样需要搬移。
    file_core::data_dir_migration::migrate_legacy_config_dir(
        &file_core::app_dirs::user_config_dir(),
    );
    let action = match command_line::parse_process_arguments() {
        Ok(action) => action,
        Err(error) => {
            eprintln!("bennu: {error}\nTry 'bennu --help' for more information.");
            return std::process::ExitCode::from(2);
        }
    };

    let primary_request = match &action {
        command_line::CommandLineAction::Edit(paths) => {
            Some(desktop_linux::PrimaryRequest::EditFiles(paths.clone()))
        }
        command_line::CommandLineAction::Search(text) => {
            Some(desktop_linux::PrimaryRequest::Search(text.clone()))
        }
        command_line::CommandLineAction::Instance(command_line::InstanceCommand::OpenSuperBox) => {
            Some(desktop_linux::PrimaryRequest::OpenSuperBox)
        }
        command_line::CommandLineAction::Instance(command_line::InstanceCommand::Show) => {
            Some(desktop_linux::PrimaryRequest::ShowMainWindow)
        }
        command_line::CommandLineAction::Instance(command_line::InstanceCommand::Toggle) => {
            Some(desktop_linux::PrimaryRequest::ToggleMainWindow)
        }
        _ => None,
    };
    // `--new-window` 不看“启动行为”设置。
    let (application_launch_request, activation_service, launch_window_override) = match action {
        command_line::CommandLineAction::Launch(request) => (Some(request), false, None),
        command_line::CommandLineAction::LaunchInNewWindow(request) => (
            Some(request),
            false,
            Some(config::LaunchWindowPolicy::OpenNewWindow),
        ),
        // 关窗口不需要启动：开着就让它关，没开就没有东西可关。
        command_line::CommandLineAction::Instance(command_line::InstanceCommand::Hide) => {
            return match desktop_linux::DesktopActivationRuntime::hide_primary_window() {
                Ok(()) => std::process::ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("bennu: desktop activation failed: {error}");
                    std::process::ExitCode::FAILURE
                }
            };
        }
        command_line::CommandLineAction::Instance(_)
        | command_line::CommandLineAction::Edit(_)
        | command_line::CommandLineAction::Search(_) => (
            Some(command_line::ApplicationLaunchRequest::ConfiguredStartup),
            false,
            None,
        ),
        command_line::CommandLineAction::ActivationService => (None, true, None),
        command_line::CommandLineAction::FileChooserService => {
            // 进程里所有读写状态库的地方共用这一份连接，挑渲染方式时就要读。
            let _state_database =
                bennu_state::StateDatabase::open(config::default_state_database_path());
            let rendering = startup_rendering::choose_startup_rendering();
            return match portal_backend::run(rendering.backend.gpu_works()) {
                Ok(()) => std::process::ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("bennu: file chooser service failed: {error}");
                    std::process::ExitCode::FAILURE
                }
            };
        }
        command_line::CommandLineAction::DesktopSearchService => {
            runtime_logging::init();
            return match desktop_search::run(config::stored_terminal_emulator()) {
                Ok(()) => std::process::ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("bennu: desktop search service failed: {error}");
                    std::process::ExitCode::FAILURE
                }
            };
        }
        command_line::CommandLineAction::RendererProbe => {
            return match startup_rendering::run_renderer_probe_process() {
                Ok(()) => std::process::ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("bennu: renderer probe failed: {error}");
                    std::process::ExitCode::FAILURE
                }
            };
        }
        command_line::CommandLineAction::PrintHelp => {
            print!("{}", command_line::HELP_TEXT);
            return std::process::ExitCode::SUCCESS;
        }
        command_line::CommandLineAction::PrintVersion => {
            print!("{}", command_line::VERSION_TEXT);
            return std::process::ExitCode::SUCCESS;
        }
    };
    if application_launch_request.is_some() {
        if let Err(error) = terminal_detach::detach_from_launching_terminal() {
            eprintln!("bennu: could not detach from the terminal: {error}");
            return std::process::ExitCode::FAILURE;
        }
    }
    startup_trace::begin_launch_from_env();

    // 进程里所有读写状态库的地方共用这一份连接；句柄全部释放后再打开会重新建表。
    // 打开失败不在这里处理：各读取方拿不到库时会各自按场景报告并回退。
    let _state_database = bennu_state::StateDatabase::open(config::default_state_database_path());

    let activation_paths = application_launch_request
        .as_ref()
        .map(command_line::ApplicationLaunchRequest::activation_paths)
        .unwrap_or_default();
    startup_trace::mark("desktop_activation_claim_started");
    // 总线叫起来的还没有窗口，头一个请求就由它自己开：照「另开窗口」再派一个进程去开的话，那个窗口不归它管，
    // `--toggle`、`--hide` 都找不到。界面起来以后才照设置来。
    let launch_window_policy = match activation_service {
        true => config::LaunchWindowPolicy::MergeIntoExisting,
        false => launch_window_override.unwrap_or_else(config::stored_launch_window_policy),
    };
    let activation_claim = match &primary_request {
        Some(request) => {
            desktop_linux::DesktopActivationRuntime::claim_or_request_primary(request.clone())
        }
        None => desktop_linux::DesktopActivationRuntime::claim_or_forward(
            &activation_paths,
            launch_window_policy.desktop(),
        ),
    };
    let activation_claim_outcome = match &activation_claim {
        Ok(desktop_linux::FileManagerActivationClaim::Primary(_)) => {
            startup_trace::DesktopActivationClaimOutcome::Primary
        }
        Ok(desktop_linux::FileManagerActivationClaim::Forwarded) => {
            startup_trace::DesktopActivationClaimOutcome::Forwarded
        }
        Ok(desktop_linux::FileManagerActivationClaim::Detached) => {
            startup_trace::DesktopActivationClaimOutcome::Detached
        }
        Ok(desktop_linux::FileManagerActivationClaim::WithoutBus(_)) => {
            startup_trace::DesktopActivationClaimOutcome::WithoutBus
        }
        Err(_) => startup_trace::DesktopActivationClaimOutcome::Failed,
    };
    startup_trace::mark_desktop_activation_claim_finished(activation_claim_outcome);
    let activation_controller = match activation_claim {
        Ok(desktop_linux::FileManagerActivationClaim::Primary(controller)) => Some(controller),
        Ok(desktop_linux::FileManagerActivationClaim::Forwarded) => {
            return std::process::ExitCode::SUCCESS;
        }
        Ok(desktop_linux::FileManagerActivationClaim::Detached) => None,
        // `--activation-service` 只有总线会来叫，没有总线就没有事可做。
        Ok(desktop_linux::FileManagerActivationClaim::WithoutBus(error)) if activation_service => {
            eprintln!("bennu: desktop activation failed: {error}");
            return std::process::ExitCode::FAILURE;
        }
        Ok(desktop_linux::FileManagerActivationClaim::WithoutBus(error)) => {
            eprintln!("bennu: no session bus, other programs cannot reach this window: {error}");
            None
        }
        Err(error) => {
            eprintln!("bennu: desktop activation failed: {error}");
            return std::process::ExitCode::FAILURE;
        }
    };

    let (application_launch_request, initial_desktop_activation) =
        match activation_controller.as_deref() {
            Some(controller) if activation_service => {
                let first_event = match controller.wait_for_initial_event() {
                    Ok(event) => event,
                    Err(error) => {
                        eprintln!("bennu: desktop activation failed: {error}");
                        return std::process::ExitCode::FAILURE;
                    }
                };
                match first_event {
                    // 刚启动的进程窗口本来就在前面：呼出和切换都不用再做什么。
                    desktop_linux::DesktopActivationEvent::FocusMainWindow(_)
                    | desktop_linux::DesktopActivationEvent::ToggleMainWindow(_) => (
                        command_line::ApplicationLaunchRequest::ConfiguredStartup,
                        None,
                    ),
                    desktop_linux::DesktopActivationEvent::HideMainWindow => {
                        return std::process::ExitCode::SUCCESS;
                    }
                    // 被问看着什么才启动的：还没有窗口，什么都没看，答完就走。
                    desktop_linux::DesktopActivationEvent::ShownFoldersRequested(reply) => {
                        reply.send(Vec::new());
                        return std::process::ExitCode::SUCCESS;
                    }
                    desktop_linux::DesktopActivationEvent::MergeWorkspace(workspace, _) => (
                        command_line::ApplicationLaunchRequest::ExplicitWorkspace(
                            command_line::ExplicitWorkspace::from_desktop_workspace(workspace),
                        ),
                        None,
                    ),
                    event @ (desktop_linux::DesktopActivationEvent::OpenProperties(_, _)
                    | desktop_linux::DesktopActivationEvent::OpenSuperBox(_)
                    | desktop_linux::DesktopActivationEvent::Search(_, _)
                    | desktop_linux::DesktopActivationEvent::EditFiles(_, _)) => (
                        command_line::ApplicationLaunchRequest::ConfiguredStartup,
                        Some(event),
                    ),
                }
            }
            _ if activation_service => (
                // Detached：带 --activation-service 启动，但主实例已占名且策略要求新窗口。
                command_line::ApplicationLaunchRequest::ConfiguredStartup,
                None,
            ),
            // `--box`、`--edit`、`--search` 自己当了主实例：起来以后再照着做。
            _ => (
                application_launch_request.expect("ordinary launch has a request"),
                primary_request.and_then(own_activation),
            ),
        };
    runtime_logging::init();
    startup_trace::mark_runtime_logging_ready();
    if let Some(controller) = activation_controller.as_deref() {
        match controller.standard_service_status() {
            desktop_linux::StandardFileManagerServiceStatus::Owned => tracing::info!(
                target: "app_ui::desktop_activation",
                standard_name = desktop_linux::FILE_MANAGER1_BUS_NAME,
                "standard file manager D-Bus interface is active"
            ),
            desktop_linux::StandardFileManagerServiceStatus::Occupied(reason) => tracing::warn!(
                target: "app_ui::desktop_activation",
                standard_name = desktop_linux::FILE_MANAGER1_BUS_NAME,
                reason,
                "standard file manager D-Bus name is unavailable; branded activation remains active"
            ),
        }
    }
    tracing::info!(
        target: "app_ui::runtime",
        event = "application_started",
        "Bennu application started"
    );
    let startup_rendering = startup_rendering::choose_startup_rendering();
    match app::run(
        application_launch_request,
        activation_controller,
        initial_desktop_activation,
        startup_rendering,
    ) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("bennu: application runtime failed: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}

/// 自己就是主实例时，这句话要对自己说。窗口刚开，呼出、切换都不用再做什么。
fn own_activation(
    request: desktop_linux::PrimaryRequest,
) -> Option<desktop_linux::DesktopActivationEvent> {
    use desktop_linux::{DesktopActivationEvent, DesktopStartupId, PrimaryRequest};
    match request {
        PrimaryRequest::OpenSuperBox => Some(DesktopActivationEvent::OpenSuperBox(
            DesktopStartupId::none(),
        )),
        PrimaryRequest::Search(text) => Some(DesktopActivationEvent::Search(
            text,
            DesktopStartupId::none(),
        )),
        PrimaryRequest::EditFiles(paths) => Some(DesktopActivationEvent::EditFiles(
            paths,
            DesktopStartupId::none(),
        )),
        PrimaryRequest::ShowMainWindow | PrimaryRequest::ToggleMainWindow => None,
    }
}
