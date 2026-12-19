use super::entry_hover_recalc::ScrolledView;
use super::global_error::GlobalErrorSource;
use super::FileBrowser;
use crate::model::{Message, NavigationMode};
use crate::task::{Task, UiTask};
use crate::ui_request::ClipboardTarget;
use file_operations::TransferAccess;
impl FileBrowser {
    pub(crate) fn update(&mut self, message: Message) -> Task<Message> {
        if !self.application_shutdown_phase.is_running() {
            return match message {
                Message::FileOperationFinished(task_id, completion) => {
                    self.accept_application_shutdown_operation_finished(task_id, completion)
                }
                Message::FileOperationSpaceShortage { task_id, .. } => {
                    self.accept_application_shutdown_space_shortage(task_id)
                }
                Message::BrowserSessionSaved(outcome) => {
                    self.accept_application_shutdown_browser_session_saved(outcome)
                }
                Message::UserPreferencesSaved(outcome) => {
                    self.accept_application_shutdown_user_preferences_saved(outcome)
                }
                Message::ApplicationWindowClosed(window) => {
                    self.accept_application_window_closed(window)
                }
                Message::ApplicationWindowCloseCommandsFinished => {
                    self.accept_application_window_close_commands_finished()
                }
                Message::ApplicationShutdownPersisted(outcome) => {
                    self.accept_application_shutdown_persisted(outcome)
                }
                Message::DesktopActivationReceived(event) => {
                    self.accept_desktop_activation_in_background(event)
                }
                _ => Task::none(),
            };
        }
        let command = self.dispatch(message);
        // D1 单点收敛:面板开启时让预览状态跟上活动窗格选中项。
        // 面板与 Space 预览共用引擎的 preview 槽,而 clear_preview 被 30 多个
        // 交互入口(拖拽起手、菜单、选择变化……)顺手调用,面板内容随时可能被
        // 清掉;不把槽拆开,就只能在出口重新对齐一次。面板关闭时是空操作。
        let right_preview_panel_command = self.sync_right_dock_panels();
        let fullscreen_command = self.sync_main_window_video_fullscreen();
        // 预览区域的大小由窗口、右侧面板宽度和分隔条、终端开关一起决定，改它的入口很多：
        // 在出口比一次，变了才让引擎重新看放大后要多少像素（超大图要补读露出来的块）。
        let preview_surface_command = self
            .preview_engine
            .preview_surface_resized(self.preview_surface_viewport())
            .map(Message::Preview);
        let entry_tags_command = self.start_entry_attribute_reads();
        let folder_styles_command = self.start_folder_style_reads();
        let git_status_command = self.sync_git_status();
        // 状态栏统计对不上了（换了列表、补到了文件信息）就交给后台重数，界面线程不整份看一遍。
        let directory_totals_command = self.count_stale_directory_totals();
        // 分组键对不上了（换了分组方式、补到了文件信息、过了零点）就交给后台重算。
        let root_groups_command = self.compute_stale_root_groups();
        let window_icon_command = self.sync_window_icons();
        let tab_strip_command = self.reveal_active_tabs();
        self.sync_tondo_windows();
        Task::batch([
            command,
            right_preview_panel_command,
            fullscreen_command,
            crate::task::Task::preview(preview_surface_command),
            entry_tags_command,
            folder_styles_command,
            git_status_command,
            directory_totals_command,
            root_groups_command,
            window_icon_command,
            tab_strip_command,
        ])
    }

    /// 消息分派体：自 update 的主 match 提出，出口收敛钩子只在 update 里执行一次。
    fn dispatch(&mut self, message: Message) -> Task<Message> {
        let command = match message {
            Message::StartupEnvironmentLoaded(startup_environment) => {
                self.accept_startup_environment(*startup_environment)
            }
            Message::Preview(preview_message) => self.handle_preview_message(preview_message),
            Message::SidebarLocationsLoaded(sidebar_locations) => {
                self.accept_sidebar_locations(sidebar_locations)
            }
            Message::SidebarDevicesLoaded(devices) => self.accept_sidebar_devices(devices),
            Message::StorageChanged => Task::batch([
                self.refresh_sidebar_devices(),
                self.refresh_network_mount_states(),
            ]),
            Message::SidebarDeviceHovered(id) => self.handle_sidebar_device_hovered(id),
            Message::SidebarDeviceHoverCleared(id) => self.handle_sidebar_device_hover_cleared(id),
            Message::SidebarDevicePressed(id) => self.handle_sidebar_device_pressed(id),
            Message::SidebarDeviceMiddlePressed(pane_id, id) => {
                self.handle_sidebar_device_middle_pressed(pane_id, id)
            }
            Message::SidebarDeviceRightClicked(id) => self.handle_sidebar_device_right_clicked(id),
            Message::SidebarDeviceActionSelected(id, action) => {
                self.perform_sidebar_device_action(id, action)
            }
            Message::SidebarDeviceActionFinished(request, action, result) => {
                self.accept_sidebar_device_action_finished(request, action, result)
            }
            Message::EncryptedUnlock(message) => self.handle_encrypted_unlock_message(message),
            Message::NetworkAddress(message) => self.handle_network_address_message(message),
            Message::NetworkNeighborhood(message) => {
                self.handle_network_neighborhood_message(message)
            }
            Message::AdminFolder(message) => self.handle_admin_folder_message(message),
            Message::NetworkConnection(message) => self.handle_network_connection_message(message),
            Message::StateDatabaseLoaded(operation_store) => {
                self.accept_state_database(operation_store)
            }
            Message::DirectoryDiscoveryBatch(request, batch) => {
                self.accept_directory_discovery_batch(request, batch)
            }
            Message::DirectoryEntriesReady(request, Ok(prebuilt)) => {
                self.accept_directory_discovery(request, prebuilt)
            }
            Message::DirectoryEntriesReady(request, Err(failure)) => {
                self.accept_directory_load_failure(request, failure)
            }
            Message::DirectoryMetadataResolved(request, outcome) => {
                self.accept_directory_metadata_resolution(request, outcome)
            }
            Message::ListingResorted(request, sorted) => {
                self.accept_listing_resorted(request, sorted)
            }
            Message::DirectoryTotalsCounted(pane_id, counted) => {
                self.accept_directory_totals(pane_id, counted)
            }
            Message::RootGroupKeysComputed(pane_id, keys) => {
                self.accept_root_group_keys(pane_id, keys)
            }
            Message::TrashLoaded(generation, outcome) => {
                self.accept_trash_refresh_completion(generation, outcome)
            }
            Message::TrashWarningsToggled => {
                self.trash_refresh.toggle_warning_details();
                Task::none()
            }
            Message::OpenFileFinished(_, Ok(())) => {
                self.retract_global_error(GlobalErrorSource::Launch);
                Task::none()
            }
            Message::OpenFileFinished(path, Err(error)) => {
                self.request_open_with_after_default_open_failed(path, error)
            }
            Message::OpenWith(message) => self.update_open_with(message),
            Message::OpenTerminalFinished(Ok(())) | Message::NewWindowOpenFinished(Ok(())) => {
                self.retract_global_error(GlobalErrorSource::Launch);
                Task::none()
            }
            Message::OpenTerminalFinished(Err(error))
            | Message::NewWindowOpenFinished(Err(error)) => {
                self.show_global_error_from(GlobalErrorSource::Launch, error);
                Task::none()
            }
            Message::FileProperties(properties_message) => {
                self.accept_file_properties_message(properties_message)
            }
            Message::FileOperationProgressed(task_id, progress) => {
                self.operation_queue.update_progress(task_id, progress);
                Task::none()
            }
            Message::FileOperationIncomingChanged { task_id, changes } => {
                self.operation_queue.update_incoming(task_id, changes);
                Task::none()
            }
            Message::FileOperationScanned {
                task_id,
                scanned_items,
            } => {
                self.operation_queue.update_scan(task_id, scanned_items);
                Task::none()
            }
            Message::FileOperationSpaceShortage { task_id, shortage } => {
                self.accept_space_shortage(task_id, shortage)
            }
            Message::SpaceShortageAnswered(answer) => self.answer_space_shortage(answer),
            Message::FileOperationMovesRenamed { moves } => {
                self.accept_file_operation_moves_renamed(moves)
            }
            Message::FileOperationFinished(task_id, completion) => {
                self.accept_file_operation_finished(task_id, completion)
            }
            Message::StateDatabaseChanged => self.reread_user_preferences_command(),
            Message::StoredUserPreferencesRead(read) => self.accept_stored_user_preferences(read),
            Message::OperationProgressAnimationTick => {
                self.operation_progress_animation_frame =
                    self.operation_progress_animation_frame.wrapping_add(1);
                Task::none()
            }
            Message::FileDragSpringOpenTick => self.handle_file_drag_spring_open_tick(),
            Message::DesktopNotificationPublished(outcome) => {
                self.accept_desktop_notification_published(outcome)
            }
            Message::FileOperationIndicatorPressed => {
                self.context_menu = None;
                self.open_with = None;
                if self.operation_queue.is_panel_open() {
                    self.operation_queue.close_panel();
                } else {
                    // 打开面板 = 都看过了，LocalSend 收发也一样。
                    self.operation_queue.open_panel();
                    self.transfer_tasks.mark_all_read();
                }
                Task::none()
            }
            Message::FileOperationListDismissed => {
                self.operation_queue.close_panel();
                Task::none()
            }
            Message::FileOperationPauseToggled(task_id) => {
                self.operation_queue.toggle_pause(task_id);
                Task::none()
            }
            Message::FileOperationCancelRequested(task_id) => {
                self.operation_queue.cancel(task_id);
                Task::none()
            }
            Message::FileOperationDetailsCopyRequested(task_id) => {
                self.context_menu = None;
                self.operation_queue
                    .tasks()
                    .iter()
                    .find(|task| task.id == task_id)
                    .map(crate::operation_queue_display::file_operation_copy_text)
                    .map(|text| Task::write_clipboard(ClipboardTarget::Standard, text))
                    .unwrap_or_else(Task::none)
            }
            Message::FileOperationMenuRequested(task_id) => {
                self.open_file_operation_menu(task_id);
                Task::none()
            }
            Message::FileOperationLandingOpened(task_id) => {
                self.open_file_operation_landing(task_id)
            }
            Message::FileOperationRetryRequested(task_id) => self.retry_file_operation(task_id),
            Message::FileOperationClearRequested(task_id) => {
                self.operation_queue.clear_terminal_task(task_id);
                self.close_task_panel_once_empty();
                Task::none()
            }
            Message::FileOperationClearFinishedRequested => {
                self.operation_queue.clear_terminal_tasks();
                self.transfer_tasks.clear_finished();
                self.close_task_panel_once_empty();
                Task::none()
            }
            Message::ThumbnailLoaded(outcome) => self.accept_thumbnail(outcome),
            // 读到了封面的文件夹要排上缩略图（排的时候按条目算请求，这时才算得出封面的）。
            Message::EntryAttributesFound => self.schedule_thumbnail_refresh(),
            Message::FolderStylesRead(read) => {
                self.folder_styles.accept(read);
                Task::none()
            }
            Message::GitStatus(message) => self.handle_git_status_message(message),
            Message::Tags(message) => self.handle_tag_message(message),
            Message::IconGridDirectoryToggled(pane_id, anchor) => {
                self.toggle_icon_grid_directory(pane_id, anchor)
            }
            Message::ListDirectoryToggled(pane_id, path) => {
                self.toggle_list_directory(pane_id, path)
            }
            Message::ListSelectionChosen(pane_id, chosen) => {
                self.choose_list_selection(pane_id, chosen)
            }
            Message::GridSelectionChosen(pane_id, chosen) => {
                self.choose_grid_selection(pane_id, chosen)
            }
            Message::FilesDropped(target, uris, origin) => {
                self.accept_files_dropped(target, uris, origin)
            }
            Message::PaneFocused(pane_id) => {
                self.activate_pane(pane_id);
                Task::none()
            }
            Message::DragRestedOnFolder(pane_id, directory) => {
                self.open_rested_folder(pane_id, directory)
            }
            Message::SidebarWidthDragged(width) => {
                self.drag_sidebar_width(width);
                Task::none()
            }
            Message::SidebarWidthChosen(width) => self.choose_sidebar_width(width),
            Message::ColumnShareDragged(column_index, share) => {
                self.drag_column_share(column_index, share);
                Task::none()
            }
            Message::ColumnShareChosen(column_index, share) => {
                self.choose_column_share(column_index, share)
            }
            Message::ListColumnsResized(widths) => {
                self.resize_list_columns(widths);
                Task::none()
            }
            Message::ListColumnsResizeChosen(widths) => self.choose_list_column_widths(widths),
            Message::ColumnSelectionChosen(pane_id, directory, chosen) => {
                self.choose_column_selection(pane_id, directory, chosen)
            }
            Message::ListSortColumnChosen(pane_id, column) => {
                self.activate_pane(pane_id);
                self.select_list_sort_column(pane_id, column)
            }
            Message::FlatEntryClicked(pane_id, path) => {
                self.activate_pane(pane_id);
                if self.pane_drag.is_some() || self.ctrl_shift_pane_drag_shortcut_is_pressed() {
                    return Task::none();
                }
                self.handle_flat_entry_clicked(path)
            }
            Message::ListHeaderRightClicked(pane_id) => self.open_list_column_menu(pane_id),
            Message::ListColumnVisibilityToggled(column) => {
                self.toggle_list_column_visibility(column)
            }
            Message::FileGroupingModeSelected(mode) => self.select_file_grouping_mode(mode),
            Message::FileGroupingRailTargetSelected { pane, group_index } => {
                self.scroll_to_file_group_target(pane, group_index)
            }
            Message::FileGroupingRailCursorEntered(pane_id) => {
                self.enter_file_grouping_rail(pane_id)
            }
            Message::FileGroupingRailCursorExited(pane_id) => {
                self.exit_file_grouping_rail(pane_id);
                Task::none()
            }
            Message::ListColumnResizeStarted(pane_id, column) => {
                self.start_list_column_resize_drag(pane_id, column)
            }
            Message::ListColumnReorderStarted(pane_id, column) => {
                self.start_list_column_reorder_drag(pane_id, column)
            }
            Message::ListHeaderColumnEntered(pane_id, column) => {
                self.enter_list_header_column(pane_id, column)
            }
            Message::ListHeaderColumnExited(pane_id, column) => {
                self.exit_list_header_column(pane_id, column)
            }
            Message::ListDirectorySummaryLoaded(request, outcome) => {
                self.accept_list_directory_summary(request, outcome)
            }
            Message::ColumnEntryClicked(pane_id, path) => {
                self.activate_pane(pane_id);
                if self.pane_drag.is_some() || self.ctrl_shift_pane_drag_shortcut_is_pressed() {
                    return Task::none();
                }
                self.handle_column_entry_clicked(path)
            }
            Message::EntryReleased(pane_id, path) => {
                let releasing_file_drag = self.file_drag.is_some();
                let release_directory = releasing_file_drag
                    .then(|| self.file_drag_release_directory_for_entry(pane_id, &path))
                    .flatten();
                if !releasing_file_drag {
                    self.activate_pane(pane_id);
                }
                let tab_drag_finished = self.finish_tab_drag();
                let pane_drag_finished = self.finish_pane_drag();
                Task::batch([
                    tab_drag_finished,
                    pane_drag_finished,
                    self.finish_sidebar_bookmark_drag(),
                    self.finish_sidebar_resize_drag_command(),
                    self.finish_right_dock_drag(),
                    self.finish_column_resize_drag_command(),
                    self.finish_list_column_resize_drag_command(),
                    self.finish_list_column_reorder_drag_command(),
                    self.finish_drag_selection(release_directory),
                    self.schedule_thumbnail_refresh(),
                    self.request_breadcrumb_drop_target_bounds_measurement(),
                ])
            }
            Message::EntryRightClicked(pane_id, path) => {
                self.activate_pane(pane_id);
                self.handle_entry_right_clicked(path)
            }
            Message::EntryHovered(pane_id, path) => {
                if pane_id == self.active_pane_id() {
                    self.handle_entry_hovered(path)
                } else if self.file_drag.is_some() {
                    self.handle_file_drag_entry_hovered_in_pane(pane_id, path)
                } else {
                    Task::none()
                }
            }
            Message::EntryHoverCleared(pane_id, path) => {
                if pane_id == self.active_pane_id() {
                    self.handle_entry_hover_cleared(path)
                } else if self.file_drag.is_some() {
                    self.handle_file_drag_entry_hover_cleared_in_pane(pane_id, path)
                } else {
                    Task::none()
                }
            }
            Message::DropTargetHovered(pane_id, directory) => {
                if pane_id == self.active_pane_id() {
                    self.handle_drop_target_hovered(directory)
                } else if self.file_drag.is_some() {
                    self.handle_file_drag_drop_target_hovered_in_pane(pane_id, directory)
                } else {
                    Task::none()
                }
            }
            Message::BreadcrumbDropTargetHovered(pane_id, directory) => {
                if pane_id == self.active_pane_id() {
                    self.handle_breadcrumb_drop_target_hovered(directory)
                } else if self.file_drag.is_some() {
                    self.handle_file_drag_drop_target_hovered_in_pane(pane_id, directory)
                } else {
                    Task::none()
                }
            }
            Message::BreadcrumbDropTargetHoverCleared(pane_id, directory) => {
                if pane_id == self.active_pane_id() {
                    self.handle_breadcrumb_drop_target_hover_cleared(directory)
                } else if self.file_drag.is_some() {
                    self.handle_file_drag_drop_target_hover_cleared_in_pane(pane_id, directory)
                } else {
                    Task::none()
                }
            }
            Message::DropTargetHoverCleared(pane_id, directory) => {
                if pane_id == self.active_pane_id() {
                    self.handle_drop_target_hover_cleared(directory)
                } else if self.file_drag.is_some() {
                    self.handle_file_drag_drop_target_hover_cleared_in_pane(pane_id, directory)
                } else {
                    Task::none()
                }
            }
            Message::DropTargetReleased(pane_id, directory) => {
                let release_directory = if self.file_drag.is_some() {
                    self.file_drag_release_directory_for_drop_target(pane_id, directory)
                } else {
                    None
                };
                let tab_drag_finished = self.finish_tab_drag();
                let pane_drag_finished = self.finish_pane_drag();
                Task::batch([
                    tab_drag_finished,
                    pane_drag_finished,
                    self.finish_sidebar_bookmark_drag(),
                    self.finish_sidebar_resize_drag_command(),
                    self.finish_right_dock_drag(),
                    self.finish_column_resize_drag_command(),
                    self.finish_list_column_resize_drag_command(),
                    self.finish_list_column_reorder_drag_command(),
                    self.finish_drag_selection(release_directory),
                    self.schedule_thumbnail_refresh(),
                    self.request_breadcrumb_drop_target_bounds_measurement(),
                ])
            }
            Message::BlankPressed(pane_id, area) => self.press_blank(pane_id, area),
            Message::ColumnBlankRightClicked(pane_id, directory) => {
                self.activate_pane(pane_id);
                self.handle_column_blank_right_clicked(directory)
            }
            Message::BlankAreaRightClicked(pane_id, directory) => {
                self.activate_pane(pane_id);
                self.handle_blank_area_right_clicked(directory)
            }
            Message::TrashBlankAreaRightClicked(pane_id) => {
                self.activate_pane(pane_id);
                self.handle_trash_blank_area_right_clicked()
            }
            Message::SidebarHovered(path) => self.handle_sidebar_hovered(path),
            Message::SidebarTrashHovered => self.handle_sidebar_trash_hovered(),
            Message::SidebarTrashHoverCleared => {
                self.sidebar_trash_hovered = false;
                Task::none()
            }
            Message::SidebarHoverCleared(path) => self.handle_sidebar_hover_cleared(path),
            Message::SidebarPointerMoved => self.follow_in_app_drag_over_sidebar(),
            Message::SidebarPointerExited => self.clear_sidebar_bookmark_drop_slot(),
            Message::SidebarBookmarkPressed(path) => self.start_sidebar_bookmark_drag(path),
            Message::SidebarBookmarkRightClicked(path) => {
                self.handle_sidebar_bookmark_right_clicked(path)
            }
            Message::SidebarBookmarkEntered(path) => self.handle_sidebar_bookmark_entered(path),
            Message::SidebarBookmarkReleased => self.finish_sidebar_bookmark_drag(),
            Message::SidebarBookmarkAddRequested(path) => self.add_sidebar_bookmark(path),
            Message::SidebarBookmarkDeleteRequested(path) => self.delete_sidebar_bookmark(path),
            Message::SmartFolderOpened(query) => self.open_smart_folder(&query),
            Message::SmartFolderRightClicked(query) => self.open_smart_folder_menu(query),
            Message::SmartFolderRemoved(query) => self.remove_smart_folder(&query),
            Message::SidebarResizeStarted => self.start_sidebar_resize_drag(),
            Message::RightDock(message) => self.handle_right_dock_message(message),
            Message::Toolbar(message) => self.handle_toolbar_message(message),
            Message::InfoPanel(message) => self.handle_info_panel_message(message),
            Message::DockHover(message) => self.handle_dock_hover_message(message),
            Message::FolderTree(message) => self.handle_folder_tree_message(message),
            Message::UndoFileOperations(count) => self.undo_file_operations(count),
            Message::SplitResizeStarted => self.start_split_resize(self.cursor_or_origin()),
            Message::TerminalPanel(message) => self.handle_terminal_panel_message(message),
            Message::CursorMoved { window, position } => {
                self.update_pointer_motion(window, position)
            }
            Message::CursorLeft { window } => {
                if self.preview_engine.preview_window == Some(window) {
                    let preview_engine = &mut self.preview_engine;
                    preview_engine.cancel_preview_window_initial_controls_hide();
                    preview_engine.preview_window_pointer_y = None;
                    // 指针带着按下的左键离开预览窗口时，窗口外收不到
                    // release，就地结束平移，避免回进窗口后误跳偏移。
                    preview_engine.image_viewports.window.panning = false;
                    preview_engine.preview_window_bottom_controls.start_hide();
                    return Task::none();
                }
                if window == self.main_window {
                    // 窗口内拖动期间收不到 release，必须在离开窗口时把
                    // 拖放交给合成器，否则窗口外松手会挂起。
                    return self.start_native_file_drag_for_cursor_left();
                }
                Task::none()
            }
            Message::ColumnBrowserCursorEntered(pane_id) => {
                // 悬停不聚焦:窗格激活只由点击/键盘驱动,悬停仅记录
                // 光标所在的浏览内容区,供 Ctrl+Shift 分栏拖拽判定起点。
                self.cursor_over_browser_content_pane = Some(pane_id);
                Task::none()
            }
            Message::ColumnBrowserCursorExited(pane_id) => {
                if self.cursor_over_browser_content_pane == Some(pane_id) {
                    self.cursor_over_browser_content_pane = None;
                    self.clear_cursor_paste_target()
                } else {
                    Task::none()
                }
            }
            Message::KeyboardContextMenuAnchorMeasured(bounds) => {
                self.open_context_menu_at_measured_selection(&bounds)
            }
            Message::ColumnEntryBoundsMeasured(bounds, viewports) => {
                let drag_icon_preload = self.refresh_file_drag_preview_layout(&bounds);
                self.note_file_drag_viewport(&bounds, &viewports);
                Task::batch([
                    drag_icon_preload,
                    self.update_selection_from_column_entry_bounds(bounds),
                ])
            }
            Message::BreadcrumbDropTargetBoundsMeasured(generation, bounds) => {
                self.accept_breadcrumb_drop_target_bounds(generation, bounds)
            }
            Message::FileDropLayoutMeasured(request, bounds) => {
                self.accept_drop_layout(request, bounds)
            }
            Message::PaneCursorEntered(pane_id) => {
                self.hovered_pane_id = Some(pane_id);
                Task::none()
            }
            Message::PaneCursorExited(pane_id) => {
                self.clear_list_header_hover_in_pane(pane_id);
                if self.hovered_pane_id == Some(pane_id) {
                    self.hovered_pane_id = None;
                }
                Task::none()
            }
            Message::KeyboardModifiersChanged(modifiers) => {
                self.keyboard_modifiers = modifiers;
                if self.promote_ctrl_shift_pane_drag_from_active_pointer_drag() {
                    self.update_pane_drag(self.cursor_or_origin());
                }
                Task::none()
            }
            Message::KeyboardKeyPressed {
                key,
                modified_key,
                modifiers,
                status,
            } => {
                let traverses_focus = matches!(
                    key.as_ref(),
                    iced::keyboard::Key::Named(iced::keyboard::key::Named::Tab)
                ) && !modifiers.alt()
                    && !modifiers.control()
                    && !modifiers.command();
                let keyboard_command =
                    self.handle_keyboard_key_pressed(key, modified_key, modifiers, status);
                if traverses_focus {
                    Task::batch([
                        keyboard_command,
                        self.request_search_input_focus_check(
                            crate::model::SearchInputFocusCheckOrigin::KeyboardTraversal,
                        ),
                    ])
                } else {
                    keyboard_command
                }
            }
            Message::DuplicatesFound { folder, copies } => {
                self.accept_duplicates_found(folder, copies)
            }
            Message::FileContentKeyRouted(content_key) => {
                self.invoke_routed_file_content_key(content_key)
            }
            Message::LetterInputDeadlinePassed => {
                let now = std::time::Instant::now();
                self.type_ahead.expire(now);
                self.vim.expire(now);
                Task::none()
            }
            Message::LetterModeSelected(mode) => self.select_letter_mode(mode),
            Message::SuperBoxDefaultModeSelected(mode) => self.select_super_box_default_mode(mode),
            Message::SuperBoxFoundInColumnsSelected(choice) => {
                self.select_super_box_found_in_columns(choice)
            }
            Message::ShortcutCaptureStarted(action, slot) => {
                self.start_shortcut_capture(action, slot)
            }
            Message::ShortcutCaptureCanceled => self.cancel_shortcut_capture(),
            Message::ShortcutKeyRecorded(press) => self.record_shortcut_key(press),
            Message::ShortcutCapturedKeyRemoved => self.remove_captured_shortcut_key(),
            Message::ShortcutBindingReset(action) => self.reset_shortcut_keys(action),
            Message::WindowPointerReleased(status) => {
                self.release_pointer();
                // 拖工具栏项时松手落在哪个控件上（面板的瓦片、栏上的按钮）都算放下。
                let toolbar_drop = self.finish_toolbar_drag();
                let finished = match status {
                    iced::event::Status::Captured => self.finish_tab_drag_from_captured_release(),
                    iced::event::Status::Ignored => self.finish_pointer_drag_interactions(),
                };
                Task::batch([toolbar_drop, finished])
            }
            Message::DragSelectionFinished => self.finish_pointer_drag_interactions(),
            Message::GlobalErrorNotificationElapsed(generation) => {
                self.expire_global_error_notification(generation);
                Task::none()
            }
            Message::GlobalErrorNotificationPointerEntered(generation) => {
                self.pause_global_error_notification(generation);
                Task::none()
            }
            Message::GlobalErrorNotificationPointerExited(generation) => {
                self.resume_global_error_notification(generation);
                Task::none()
            }
            Message::GlobalErrorNotificationDismissed(generation) => {
                self.dismiss_global_error_notification(generation);
                Task::none()
            }
            Message::DismissFloating => self.dismiss_floating(),
            Message::ArchiveCreation(message) => self.handle_archive_creation_message(message),
            Message::Convert(message) => self.handle_convert_message(message),
            Message::Action(message) => self.handle_action_message(message),
            Message::SuperBox(message) => self.handle_super_box_message(message),
            Message::Checksum(message) => self.handle_checksum_message(message),
            Message::ArchiveExtraction(message) => self.handle_archive_extraction_message(message),
            Message::ArchiveMemberPassword(message) => {
                self.handle_archive_member_password_message(message)
            }
            Message::ArchiveMemberPasswordRequested {
                action,
                invalid_retry,
            } => self.request_archive_member_password(action, invalid_retry),
            Message::BatchRename(message) => self.handle_batch_rename_message(message),
            Message::Transfer(message) => self.handle_transfer_message(message),
            Message::FileContextMenuExpansionChanged(expansion) => {
                self.update_file_context_menu_expansion(expansion)
            }
            Message::DeleteSelectedPermanently => self.delete_selected_permanently(),
            Message::ContextMenuPreviewExpansionChanged(expansion) => {
                self.update_context_menu_preview_expansion(expansion)
            }
            Message::DestructiveActionConfirmed => self.confirm_destructive_action(),
            Message::DestructiveActionCanceled => self.cancel_destructive_action(),
            Message::AuxiliaryWindowCloseRequested(window) => self.close_auxiliary_window(window),
            Message::MainWindowLaidOut(size) => self.accept_main_window_layout_size(size),
            Message::AuxiliaryWindowResized(window, width, height) => {
                let resize_command = self.handle_auxiliary_window_resized(window, width, height);
                Task::batch([resize_command, self.observe_window_maximized(window)])
            }
            Message::WindowMinimizeRequested(window) => self.minimize_window(window),
            Message::WindowMaximizeToggled(window) => self.toggle_window_maximized(window),
            Message::WindowMaximizedObserved(window, frame_state) => {
                self.accept_window_maximized_observation(window, frame_state)
            }
            Message::WindowDragRequested(window) => self.start_window_drag(window),
            Message::WindowResizeRequested(window, direction) => {
                self.start_window_resize(window, direction)
            }
            Message::WindowFocused(window) => self.handle_window_focused(window),
            Message::WindowUnfocused(window) => self.handle_window_unfocused(window),
            Message::WindowPointerPressed {
                window,
                button,
                status,
            } => {
                self.hold_pointer(window, button);
                self.handle_window_pointer_pressed(window, button, status)
            }
            Message::AddressEditingRequested(pane_id) => self.begin_address_editing(pane_id),
            Message::BreadcrumbSegmentPressed(pane_id, target) => {
                self.activate_breadcrumb_target(pane_id, target)
            }
            Message::AddressDraftChanged(pane_id, value) => {
                self.update_address_draft(pane_id, value)
            }
            Message::AddressEditingSubmitted(pane_id) => self.submit_address_editing(pane_id),
            Message::AddressSuggestionSelected(pane_id, target) => {
                self.submit_address_suggestion(pane_id, target)
            }
            Message::AddressSuggestionInputStabilized(request) => {
                self.load_stable_address_suggestions(request)
            }
            Message::AddressSuggestionsLoaded(request, suggestions) => {
                self.accept_address_suggestions(request, suggestions)
            }
            Message::AddressBarScrolled => self.request_breadcrumb_drop_target_bounds_measurement(),
            Message::SearchInputChanged(value) => self.update_search_input(value),
            Message::SearchInputStabilized(request) => {
                self.accept_search_input_stabilization(request)
            }
            Message::SearchSubmitted => self.submit_search_input(),
            Message::SearchHistoryKeywordSelected(keyword) => {
                self.select_search_history_keyword(keyword)
            }
            Message::SearchHistoryKeywordRemoved(keyword) => {
                self.remove_search_history_keyword(&keyword)
            }
            Message::SearchHistoryCleared => self.clear_search_history(),
            Message::SearchInputFocusChecked(request, focus) => {
                self.search_history_interaction
                    .accept_input_focus_check(request, focus);
                if !self.search_history_interaction.input_is_focused() {
                    self.summoned_search_box = false;
                }
                Task::none()
            }
            Message::SearchHistoryPopupPointerEntered => {
                self.search_history_interaction.enter_popup();
                Task::none()
            }
            Message::SearchHistoryPopupPointerExited => {
                self.search_history_interaction.exit_popup();
                Task::none()
            }
            Message::SearchFilterMenuOpened(menu) => self.open_search_filter_menu(menu),
            Message::SearchFilterMenuClosed => self.close_search_filter_menu(),
            Message::SearchFilterPicked(pick) => self.pick_search_filter(pick),
            Message::SearchEntryTypeToggled(entry_type) => {
                self.toggle_search_entry_type(entry_type)
            }
            Message::SearchTagToggled(tag) => self.toggle_search_tag(tag),
            Message::SearchRegexToggled => self.toggle_search_regex(),
            Message::SearchDateFieldSelected(date_field) => {
                self.select_search_date_field(date_field)
            }
            Message::SearchCustomExtensionsChanged(value) => {
                self.update_search_custom_extensions(value)
            }
            Message::SearchCustomSizeMinChanged(value) => self.update_search_custom_size_min(value),
            Message::SearchCustomSizeMaxChanged(value) => self.update_search_custom_size_max(value),
            Message::SearchFiltersReset => self.reset_search_filters(),
            Message::SearchKeywordCleared => self.clear_search_keyword(),
            Message::SearchWorkspaceClosed => self.close_search_workspace(),
            Message::SearchResultsLoaded(request, outcome) => {
                self.accept_search_results(request, outcome)
            }
            Message::SearchScopeRootValidated(request, query, cancellation, root_is_available) => {
                self.accept_search_scope_root_validation(
                    request,
                    query,
                    cancellation,
                    root_is_available,
                )
            }
            Message::SearchDirectoryBatchLoaded(run, hits) => {
                self.accept_directory_search_batch(run, hits)
            }
            Message::SearchDirectoryFinished(run, completion) => {
                self.accept_directory_search_finished(run, completion)
            }
            Message::SearchOpenContainingDirectory(path) => {
                self.open_search_containing_directory(path)
            }
            Message::SearchServiceEnsured(request, outcome) => {
                self.accept_search_service_status(request, outcome)
            }
            Message::SearchServiceStatusRefreshRequested => self.refresh_search_service_status(),
            Message::SearchIndexSwitchPressed => self.press_search_index_switch(),
            Message::SearchIndexTurnOffCanceled => self.cancel_search_index_turn_off(),
            Message::SearchIndexTurnOffConfirmed => self.confirm_search_index_turn_off(),
            Message::SearchIndexTurnedOff(outcome) => self.accept_search_index_turned_off(outcome),
            Message::SearchServiceStatusLoaded(request, outcome) => {
                self.accept_search_service_status(request, outcome)
            }
            Message::SearchPathConfigurationLoaded(outcome) => {
                self.accept_search_path_configuration(outcome)
            }
            Message::SearchPathConfigurationApplied(outcome) => {
                self.accept_search_path_configuration_applied(outcome)
            }
            Message::SearchDirectoryFallbackConfigurationLoaded(
                generation,
                unavailable_message,
                outcome,
            ) => self.start_verified_directory_fallback(generation, unavailable_message, outcome),
            Message::SearchPathInputChanged(kind, value) => {
                self.update_search_path_input(kind, value)
            }
            Message::SearchPathInputCommitted(kind) => self.commit_search_path_input(kind),
            Message::BusiestDirectoriesLoaded(outcome) => self.accept_busiest_directories(outcome),
            Message::BusyFolderExcluded(path) => self.exclude_busy_folder(path),
            Message::SearchPathDirectoryChooserPressed(kind) => {
                self.open_search_path_directory_chooser(kind)
            }
            Message::SearchPathDirectoryChosen(kind, outcome) => {
                self.accept_search_path_directory(kind, outcome)
            }
            Message::SearchPathEntryRemoved(kind, path) => self.remove_search_path(kind, path),
            Message::SearchPathConfigurationRetryPressed => self.retry_search_path_configuration(),
            Message::SearchServiceRestartRequested => self.restart_search_service(),
            Message::SearchServiceForceRestartPressed => self.press_force_restart_search_service(),
            Message::SearchServiceForceRestartCanceled => {
                self.search_service.cancel_force_restart_confirmation();
                Task::none()
            }
            Message::SearchServiceRecoveryFinished(action, outcome) => {
                self.accept_search_service_recovery(action, outcome)
            }
            Message::SearchServiceIncidentDetailsToggled(kind) => {
                self.toggle_search_service_incident_details(kind)
            }
            Message::SearchServiceIncidentDetailsCopyRequested(kind) => {
                self.copy_search_service_incident_details(kind)
            }
            Message::SystemModeChanged(system_mode) => {
                crate::startup_trace::mark_once("system_mode_received");
                self.application_theme.replace_system_mode(system_mode);
                Task::none()
            }
            Message::MatugenColorsUpdated(Ok(colors)) => {
                self.application_theme.replace_matugen(colors);
                Task::none()
            }
            Message::MatugenColorsUpdated(Err(error)) => {
                tracing::warn!(
                    target: "app_ui::matugen_theme",
                    error = %error,
                    "matugen colors update was ignored"
                );
                Task::none()
            }
            Message::ThemeModeSelected(theme_mode) => self.select_theme_mode(theme_mode),
            Message::FileIconStyleSelected(style) => self.select_file_icon_style(style),
            Message::ColorSchemePresetSelected(color_scheme) => {
                self.select_color_scheme_preset(color_scheme)
            }
            Message::UserPreferencesSaved(result) => self.accept_user_preferences_saved(result),
            Message::AppConfigSaved(result) => self.accept_app_config_saved(result),
            Message::ColumnWidthOverrideSaved(result) => self.accept_column_width_saved(result),
            Message::BrowserSessionSaved(result) => self.accept_browser_session_saved(result),
            Message::BrowserSessionSaveDelayElapsed => {
                self.maybe_flush_pending_browser_session_save()
            }
            Message::ApplicationWindowClosed(window) => {
                self.accept_application_window_closed(window)
            }
            Message::ApplicationWindowCloseCommandsFinished
            | Message::ApplicationShutdownPersisted(_) => Task::none(),
            Message::ExpandedDirectoryDiscoveryBatch(request, batch) => {
                self.accept_expanded_directory_discovery_batch(request, batch)
            }
            Message::ExpandedDirectoryEntriesReady(request, discovery) => {
                self.accept_expanded_directory_discovery(request, discovery)
            }
            Message::ObservedDirectoryChanges(change) => self.reload_observed_directory(change),
            Message::SettingsOpened => self.open_settings(),
            Message::SettingsWindowPlaced { screen, remembered } => {
                self.open_settings_window(screen, &remembered)
            }
            Message::SettingsWindowResized(size) => {
                if let Some(window) = &mut self.settings_window {
                    window.resized(size);
                }
                Task::none()
            }
            Message::SettingsWindowSizeSaved(result) => {
                if let Err(error) = result {
                    tracing::warn!(%error, "could not remember the settings window size");
                }
                Task::none()
            }
            Message::SettingsCategorySelected(category) => self.select_settings_category(category),
            Message::SideWindowClosed(window) => self.close_side_window(window),
            Message::SideWindowKey(window, press) => self.side_window_key(window, press),
            Message::SettingsSubpageOpened(subpage) => self.select_settings_subpage(subpage),
            Message::SettingsSubpageClosed => self.close_settings_subpage(),
            Message::AboutRepositoryLinkPressed => {
                crate::commands::open_about_repository_link_command()
            }
            Message::TroubleshootingInfoCopyRequested => self.copy_troubleshooting_info(),
            Message::TroubleshootingInfoGathered(text) => {
                self.finish_troubleshooting_info_copy(text)
            }
            Message::AboutRepositoryLinkOpened(Ok(())) => {
                self.retract_global_error(GlobalErrorSource::Launch);
                Task::none()
            }
            Message::AboutRepositoryLinkOpened(Err(error)) => {
                self.show_global_error_from(GlobalErrorSource::Launch, error);
                Task::none()
            }
            Message::ContextMenuSettingsPageSelected(page) => {
                self.select_context_menu_settings_page(page)
            }
            Message::ContextMenuSettingsItemToggled { page, index } => {
                self.toggle_context_menu_settings_item(page, index)
            }
            Message::ContextMenuSettingsItemMoved { page, from, to } => {
                self.move_context_menu_settings_item(page, from, to)
            }
            Message::SettingsResetRequested(reset) => {
                self.settings_reset = Some(reset);
                Task::none()
            }
            Message::SettingsResetConfirmed => self.confirm_settings_reset(),
            Message::SettingsResetCanceled => {
                self.settings_reset = None;
                Task::none()
            }
            Message::WindowControlVisibilityToggled(kind) => {
                self.toggle_window_control_visibility(kind)
            }
            Message::WindowControlPlaced { kind, side, before } => {
                self.place_window_control(kind, side, before)
            }
            Message::WindowControlsReset => self.reset_window_controls(),
            Message::SidebarStyleSelected(style) => self.select_sidebar_style(style),
            Message::ApplicationLogsRefreshRequested => self.refresh_application_logs(),
            Message::ApplicationLogsLoaded(request, outcome) => {
                self.accept_application_logs(request, outcome)
            }
            Message::ApplicationLogThresholdSelected(threshold) => {
                self.select_application_log_threshold(threshold)
            }
            Message::ShowHiddenFilesToggled => self.toggle_show_hidden_files(),
            Message::ListDirectorySizeDisplayModeToggled => {
                self.toggle_list_directory_size_display_mode()
            }
            Message::NetworkListThumbnailDownloadsToggled => {
                self.toggle_network_list_thumbnail_downloads()
            }
            Message::HandPointerOnControlsToggled => self.toggle_hand_pointer_on_controls(),
            Message::SearchContentIndexingToggled => self.toggle_search_content_indexing(),
            Message::PreviewSizeLimitInputChanged(kind_index, value) => {
                self.update_preview_size_limit_input(kind_index, value)
            }
            Message::PreviewSizeLimitInputCommitted(kind_index) => {
                self.commit_preview_size_limit_input(kind_index)
            }
            Message::PreviewDirectoryExpandLevelsInputChanged(value) => {
                self.update_preview_directory_expand_levels_input(value)
            }
            Message::PreviewDirectoryExpandLevelsInputCommitted => {
                self.commit_preview_directory_expand_levels_input()
            }
            Message::PreviewExtensionInputChanged(kind_index, value) => {
                self.update_preview_extension_input(kind_index, value)
            }
            Message::PreviewExtensionInputCommitted(kind_index) => {
                self.add_preview_extension(kind_index)
            }
            Message::PreviewExtensionExpandToggled(kind_index) => {
                self.preview_extension_expanded[kind_index] =
                    !self.preview_extension_expanded[kind_index];
                Task::none()
            }
            Message::PreviewExtensionRemoved(kind_index, extension) => {
                self.remove_preview_extension(kind_index, &extension)
            }
            Message::LanguageSettingSelected(language_setting) => {
                self.select_language_setting(language_setting)
            }
            Message::VisibleColumnCountSelected(count) => self.select_visible_column_count(count),
            Message::ColumnWidthAdjustModeSelected(mode) => {
                self.select_column_width_adjust_mode(mode)
            }
            Message::BlankDoubleClickSelected(choice) => {
                if self.user_config.blank_double_click == choice {
                    return Task::none();
                }
                self.user_config.blank_double_click = choice;
                self.persist_user_preferences_command()
            }
            Message::StartupLocationPolicySelected(policy) => {
                self.select_startup_location_policy(policy)
            }
            Message::LaunchWindowPolicySelected(policy) => self.select_launch_window_policy(policy),
            Message::StartupSessionClassified(classified) => self.accept_startup_plan(classified),
            Message::StartupCustomDirectoryInputChanged(value) => {
                self.update_startup_custom_directory_input(value)
            }
            Message::StartupCustomDirectoryCommitted => {
                self.commit_startup_custom_directory_input()
            }
            Message::StartupCustomDirectoryValidated(request, availability) => {
                self.accept_startup_directory_validation(request, availability)
            }
            Message::TerminalEmulatorSelected(terminal_emulator) => {
                self.terminal_emulator = terminal_emulator.clone();
                self.user_config.terminal_emulator = terminal_emulator;
                self.persist_user_preferences_command()
            }
            Message::TerminalShellSelected(shell) => {
                self.user_config.terminal_shell = shell;
                self.persist_user_preferences_command()
            }
            Message::RenderingGpuPreferenceSelected(preference) => {
                self.select_rendering_gpu_preference(preference)
            }
            Message::RestartRequested => self.restart_to_apply_settings(),
            Message::RestartNoticeDismissed => self.dismiss_restart_notice(),
            Message::InstalledFontsRead(fonts) => self.accept_installed_fonts(fonts),
            Message::InstalledTerminalsRead(terminals) => {
                self.installed_terminals = terminals;
                Task::none()
            }
            Message::FontSelected(role, family) => self.select_font(role, family),
            Message::TextSizeSelected(text_size) => self.select_text_size(text_size),
            Message::ViewDensityWheel(region, delta) => {
                self.handle_view_density_wheel(region, delta)
            }
            Message::WindowChromeAnimationTick => self.advance_window_animation_frame(),
            Message::ColumnBrowserScrolled(pane_id, offset_x, width) => {
                self.handle_column_browser_scrolled(pane_id, offset_x, width)
            }
            Message::ColumnScrolled(pane_id, directory, offset_y, height, motion) => {
                self.note_scroll_motion(
                    pane_id,
                    crate::model::LocationKey::Directory(directory.clone()),
                    motion,
                );
                Task::batch([
                    self.handle_column_scrolled(pane_id, directory, offset_y, height),
                    self.request_browser_session_save(),
                ])
            }
            Message::ListScrolled(pane_id, offset_y, viewport, motion) => {
                self.note_pane_scroll_motion(pane_id, motion);
                let scrolled = self.handle_list_scrolled(pane_id, offset_y, viewport.height);
                self.recalculate_hovered_entry_after_scroll(
                    pane_id,
                    ScrolledView::List,
                    offset_y,
                    viewport,
                );
                Task::batch([
                    scrolled,
                    self.schedule_visible_directory_metadata(
                        pane_id,
                        Some(crate::thumbnail_cache::ColumnViewport {
                            offset_y,
                            height: viewport.height,
                        }),
                    ),
                    self.request_browser_session_save(),
                ])
            }
            Message::IconGridScrolled(pane_id, offset_y, viewport, motion) => {
                self.note_pane_scroll_motion(pane_id, motion);
                let scrolled = self.handle_icon_grid_scrolled(
                    pane_id,
                    offset_y,
                    viewport.width,
                    viewport.height,
                );
                self.recalculate_hovered_entry_after_scroll(
                    pane_id,
                    ScrolledView::IconGrid,
                    offset_y,
                    viewport,
                );
                scrolled
            }
            Message::ColumnResizeStarted(pane_id, column_index) => {
                self.activate_pane(pane_id);
                self.start_column_resize_drag(column_index)
            }
            Message::OpenDirectoryFromMiddleClick(pane_id, path) => {
                self.activate_pane(pane_id);
                Task::batch([
                    self.commit_rename_if_active(),
                    self.open_directory_from_middle_click(path),
                ])
            }
            Message::ArchiveMiddlePressed(pane_id, path) => {
                // 智能解压守卫读 FileBrowser 级状态（回收站/包内），该状态
                // 跟随激活 pane；先激活被点击 pane，守卫才按真实点击上下文
                // 判定，与右键 EntryRightClicked 的入口契约一致。
                self.activate_pane(pane_id);
                self.extract_archive_from_middle_click(path)
            }
            Message::OpenTrashInNewTab(pane_id) => {
                self.activate_pane(pane_id);
                Task::batch([self.commit_rename_if_active(), self.open_trash_in_new_tab()])
            }
            Message::TabPressed(pane_id, tab_id) => {
                self.activate_pane(pane_id);
                let rename_command = self.commit_rename_if_active();
                self.start_tab_drag(pane_id, tab_id);
                Task::batch([rename_command, self.select_tab(tab_id)])
            }
            Message::TabChosen(pane_id, tab_id) => {
                self.activate_pane(pane_id);
                Task::batch([self.commit_rename_if_active(), self.select_tab(tab_id)])
            }
            Message::TabMoved(pane_id, moved, onto) => self.move_tab_onto(pane_id, moved, onto),
            Message::TabCloseRequested(pane_id, tab_id) => {
                self.activate_pane(pane_id);
                self.close_tab(tab_id)
            }
            Message::TabPointerEntered(pane_id, tab_id) => {
                self.tab_pointer_entered(pane_id, tab_id)
            }
            Message::TabPointerLeft(pane_id, tab_id) => self.tab_pointer_left(pane_id, tab_id),
            Message::TabStripWheeled(pane_id, delta) => self.switch_tab_by_wheel(pane_id, delta),
            Message::TabStripScrolled(pane_id, scroll) => {
                self.accept_tab_strip_scroll(pane_id, scroll)
            }
            Message::TabDragFinished => self.finish_tab_drag_from_captured_release(),
            Message::TabFileDropEntered(id, tab) => self.accept_tab_file_drop_entered(id, tab),
            Message::TabFileDropExited(id, tab) => self.accept_tab_file_drop_exited(id, tab),
            Message::TabFileDropReleased(id, tab) => self.accept_tab_file_drop_released(id, tab),
            Message::TabFileDropHoverElapsed(hover) => self.accept_tab_hover_elapsed(hover),
            Message::NavigateTo(path) => Task::batch([
                self.commit_rename_if_active(),
                self.navigate_to(path, NavigationMode::RecordHistory),
            ]),
            Message::OpenPath(path) => {
                Task::batch([self.commit_rename_if_active(), self.open_path(path)])
            }
            Message::SmartExtractSelected => self.smart_extract_selected(),
            Message::ExtractSelectedToArchiveFolder => self.extract_selected_to_archive_folder(),
            Message::ExtractSelectedToChosenFolder => self.choose_folder_to_extract_into(),
            Message::ExtractionFolderChosen(archives, outcome) => {
                self.extract_into_chosen_folder(archives, outcome)
            }
            Message::CheckSelectedArchives => self.check_selected_archives(),
            Message::BrowseArchive(archive) => {
                self.context_menu = None;
                self.navigate_to(archive, NavigationMode::RecordHistory)
            }
            Message::TrashOpened => Task::batch([
                self.commit_rename_if_active(),
                self.open_trash_view(NavigationMode::RecordHistory),
            ]),
            Message::Back => Task::batch([self.commit_rename_if_active(), self.navigate_back()]),
            Message::Forward => {
                Task::batch([self.commit_rename_if_active(), self.navigate_forward()])
            }
            Message::AddressInputFocusChecked(pane_id, is_focused) => {
                let checked_session_is_current = self
                    .address_editing
                    .as_ref()
                    .is_some_and(|editing| editing.pane_id == pane_id);
                if is_focused || !checked_session_is_current {
                    Task::none()
                } else {
                    self.cancel_address_editing()
                }
            }
            Message::RenameInputFocusChecked(is_focused) => {
                if is_focused {
                    Task::none()
                } else {
                    self.commit_rename_if_active()
                }
            }
            Message::PreviewWindowCloseKeyConfirmed => self.close_focused_preview_window(),
            Message::RenameInputChanged(value) => self.apply_rename_input_change(value),
            Message::RenameInputUndoRequested => self.undo_rename_input_change(),
            Message::RenameInputRedoRequested => self.redo_rename_input_change(),
            Message::RenameCanceled => self.cancel_rename(),
            Message::BeginRename(path) => self.begin_rename(path),
            Message::OpenTerminalHere(directory) => self.open_terminal_here(directory),
            Message::RenameSelected => self.commit_rename(),
            Message::CreateDirectory(directory) => {
                // 高级新建按路径建：以管理员身份看着的文件夹里只有普通新建。
                let advanced = self.keyboard_modifiers.shift()
                    && self.access_in_tab(&directory) == desktop_linux::FileAccess::Own;
                if advanced {
                    self.open_advanced_new_folder(directory)
                } else {
                    self.create_directory_in(directory)
                }
            }
            Message::AdvancedNewFolder(message) => self.handle_advanced_new_folder_message(message),
            Message::CreateEmptyFile(directory) => self.create_empty_file_in(directory),
            Message::TrashSelected => self.trash_selected(),
            Message::RestoreSelected => self.restore_selected(),
            Message::EmptyTrashRequested => self.empty_trash_requested(),
            Message::CopySelected => self.copy_selected(),
            Message::DuplicateSelected => self.duplicate_selected(),
            Message::NewFolderFromSelection => self.new_folder_from_selection(),
            Message::CopyPathSelected => self.copy_selected_path_text(),
            Message::CreateSymlinkSelected => self.create_symlinks_for_selection(),
            Message::MoveSelected => self.move_selected(),
            Message::PastePending => self.paste_pending(),
            Message::DesktopClipboardReadFinished {
                paste_target,
                fallback_operation,
                content,
            } => self.accept_desktop_clipboard_paste(paste_target, fallback_operation, content),
            Message::ClipboardFileCreated(result) => self.accept_clipboard_file_created(result),
            Message::DesktopActivationReceived(event) => self.accept_desktop_activation(event),
            Message::DesktopActivationRuntimeFailed(error) => {
                self.accept_desktop_activation_runtime_failure(error)
            }
            Message::WaylandWindowHandleLoaded(handle) => self.accept_wayland_dnd_handle(handle),
            Message::WaylandFilesDropped(drop) => self.accept_wayland_file_drop(drop),
            Message::WaylandFileDropFailed(target_session_id, details) => {
                self.accept_wayland_drop_failure(target_session_id, details)
            }
            Message::WaylandFileDragSourceEvent(event) => self.accept_wayland_source_event(event),
            Message::WaylandFileDropTargetEvent(event) => self.accept_wayland_target_event(event),
            Message::WaylandDragIconReady { gesture_id, icon } => {
                self.accept_wayland_drag_icon_ready(gesture_id, icon)
            }
            Message::WaylandDndRuntimeFailed(error) => {
                self.accept_wayland_dnd_runtime_failure(error)
            }
            Message::X11Dnd(message) => self.accept_x11_dnd_message(message),
            Message::FileDropOperationSelected(operation) => {
                self.apply_file_drop_operation(operation)
            }
            Message::FileDropCancelled => self.cancel_file_drop(),
            Message::TransferConflictsChecked {
                mode,
                access,
                transfers,
                conflicts,
            } => self.accept_transfer_conflict_review(
                mode,
                access,
                conflicts.map(|conflicts| (transfers, conflicts)),
            ),
            // 「合并」先展开只在两头都是自己的时候做。
            Message::TransferConflictMergesExpanded { mode, expansion } => {
                self.accept_transfer_conflict_review(mode, TransferAccess::OWN, expansion)
            }
            Message::TransferConflictChoiceSelected(_)
            | Message::TransferConflictApplyToAllToggled
            | Message::TransferConflictCancelRequested => {
                self.apply_transfer_conflict_message(message)
            }
        };
        command
    }
}

#[cfg(test)]
mod theme_selection_tests {
    use super::*;
    use crate::config;
    use bennu_theme::{ColorSchemePreset, ThemeMode};

    #[test]
    fn built_in_theme_selection_updates_the_active_theme() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());

        drop(browser.update(Message::ThemeModeSelected(ThemeMode::Dark)));
        drop(browser.update(Message::ColorSchemePresetSelected(ColorSchemePreset::Nord)));

        assert_eq!(browser.user_config.theme_mode, ThemeMode::Dark);
        assert_eq!(browser.user_config.color_scheme, ColorSchemePreset::Nord);
        assert!(
            browser
                .application_theme
                .active(
                    browser.user_config.theme_mode,
                    browser.user_config.color_scheme
                )
                .extended_palette()
                .is_dark
        );
    }

    #[test]
    fn matugen_follows_the_selected_mode_like_every_other_scheme() {
        let mut user_config = config::default_user_config();
        user_config.theme_mode = ThemeMode::Light;
        user_config.color_scheme = ColorSchemePreset::Matugen;
        let (mut browser, _) = FileBrowser::new(user_config);

        drop(browser.update(Message::ThemeModeSelected(ThemeMode::Dark)));

        assert_eq!(browser.user_config.theme_mode, ThemeMode::Dark);
        assert!(
            browser
                .theme(browser.main_window)
                .extended_palette()
                .is_dark
        );
    }

    #[test]
    fn a_system_mode_change_restyles_the_windows_right_away() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        assert!(
            !browser
                .theme(browser.main_window)
                .extended_palette()
                .is_dark
        );

        drop(browser.update(Message::SystemModeChanged(
            bennu_theme::AppearanceMode::Dark,
        )));

        assert!(
            browser
                .theme(browser.main_window)
                .extended_palette()
                .is_dark
        );
    }
}
