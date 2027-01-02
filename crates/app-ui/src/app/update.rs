use super::actions::ActionMessage;
use super::articles::article_refusal;
use super::global_error::GlobalErrorSource;
use super::FileBrowser;
use crate::model::{FolderDisplayMessage, Message, NavigationMode};
use crate::operation_queue_view::{queue_indicator_ring, QueueIndicatorRing};
use crate::task::{Task, UiTask};
use crate::terminal_panel::TerminalPanelMessage;
use crate::ui_request::ClipboardTarget;
use file_operations::TransferAccess;
impl FileBrowser {
    pub(crate) fn update(&mut self, message: Message) -> Task<Message> {
        if !self.application_shutdown_phase.is_running() {
            return match message {
                Message::FileOperationFinished(task_id, finished) => {
                    self.accept_application_shutdown_operation_finished(task_id, *finished)
                }
                Message::FileOperationSpaceShortage { task_id, .. } => {
                    self.operation_queue.fail_unanswered(task_id);
                    Task::none()
                }
                Message::Action(ActionMessage::StepPrepared { run, prepared }) => {
                    self.accept_application_shutdown_action_step(run, prepared)
                }
                Message::Transfer(message) => self.accept_application_shutdown_transfer(message),
                Message::TerminalPanel(message @ TerminalPanelMessage::SessionEvents(_)) => {
                    self.handle_terminal_panel_message(message)
                }
                Message::DesktopNotificationPublished(outcome) => {
                    self.accept_desktop_notification_published(outcome)
                }
                Message::BrowserSessionSaved(outcome) => {
                    self.accept_application_shutdown_browser_session_saved(outcome)
                }
                Message::UserPreferencesSaved(outcome) => {
                    self.accept_application_shutdown_user_preferences_saved(outcome)
                }
                Message::FolderDisplay(FolderDisplayMessage::Saved(outcome)) => {
                    self.accept_application_shutdown_folder_displays_saved(outcome)
                }
                Message::ArticleClosed => self.accept_article_closed_without_main_window(),
                Message::ArticleRefused(path, reason) => {
                    self.report_article_refused_without_main_window(&path, reason)
                }
                Message::StartupEnvironmentLoaded(settings) => {
                    self.accept_settings_without_main_window(*settings)
                }
                message @ (Message::SystemLookChanged(_) | Message::MatugenColorsUpdated(_)) => {
                    let command = self.dispatch(message);
                    self.sync_window_icons();
                    command
                }
                Message::ApplicationWindowClosed(window) => {
                    self.accept_application_window_closed(window)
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
        // 没开预览窗口时不用比，不为它每条消息都抄一份路径。
        let selected_before =
            (self.preview_engine.preview_window).and_then(|_| Some(self.lead_path()?.to_path_buf()));
        let command = self.dispatch(message);
        // 要在面板对齐之前：窗口关了，内容才归主窗口。
        let left_behind_command = self.close_preview_left_behind(selected_before);
        let many_chosen_command = self.look_at_many_chosen();
        // D1 单点收敛:面板开启时让预览状态跟上活动窗格选中项。
        // 面板与 Space 预览共用引擎的 preview 槽,而 clear_main_window_preview 被十几个
        // 交互入口(选择变化、导航、新建……)顺手调用,面板内容随时可能被
        // 清掉;不把槽拆开,就只能在出口重新对齐一次。面板关闭时是空操作。
        let right_preview_panel_command = self.sync_right_dock_panels();
        self.sync_main_window_video_fullscreen();
        let gallery_pictures_command = self.sync_gallery_pictures();
        let gallery_neighbours_command = self.sync_gallery_neighbours();
        // 预览区域的大小由窗口、右侧面板宽度和分隔条、终端开关一起决定，改它的入口很多：
        // 在出口比一次，变了才让引擎重排文档、重新看放大后要多少像素（超大图要补读露出来的块）。
        let preview_surface_command = self.fit_preview_to_surface();
        let entry_tags_command = self.start_entry_attribute_reads();
        let folder_photos_command = self.start_folder_photo_reads();
        let photo_shapes_command = self.start_photo_shape_reads();
        let folder_styles_command = self.start_folder_style_reads();
        let git_status_command = self.sync_git_status();
        // 状态栏统计对不上了（换了列表、补到了文件信息）就交给后台重数，界面线程不整份看一遍。
        let directory_totals_command = self.count_stale_directory_totals();
        // 分组键对不上了（换了分组方式、补到了文件信息、过了零点）就交给后台重算。
        let root_groups_command = self.compute_stale_root_groups();
        self.sync_window_icons();
        self.sync_tondo_windows();
        self.sync_launcher_progress();
        Task::batch([
            command,
            left_behind_command,
            right_preview_panel_command,
            preview_surface_command,
            gallery_pictures_command,
            gallery_neighbours_command,
            entry_tags_command,
            folder_photos_command,
            photo_shapes_command,
            folder_styles_command,
            git_status_command,
            directory_totals_command,
            root_groups_command,
            many_chosen_command,
        ])
    }

    fn sync_launcher_progress(&self) {
        self.launcher_progress.show(self.launcher_fraction());
    }

    /// 任务栏图标上该画到几成。窗口关了就收掉：在后台做的不再往这里报，固定在任务栏上的图标会停在半截。
    pub(super) fn launcher_fraction(&self) -> Option<f32> {
        if !self.main_window_open() {
            return None;
        }
        match queue_indicator_ring(&self.operation_queue, &self.transfer_tasks) {
            QueueIndicatorRing::Determinate { fraction, .. } => Some(fraction),
            QueueIndicatorRing::Hidden
            | QueueIndicatorRing::ActiveIndeterminate
            | QueueIndicatorRing::PausedIndeterminate => None,
        }
    }

    /// 消息分派体：自 update 的主 match 提出，出口收敛钩子只在 update 里执行一次。
    fn dispatch(&mut self, message: Message) -> Task<Message> {
        let command = match message {
            Message::StartupEnvironmentLoaded(startup_environment) => {
                self.accept_startup_environment(*startup_environment)
            }
            Message::Preview(preview_message) => self.handle_preview_message(preview_message),
            Message::GalleryNeighbourRead(reading, outcome) => {
                self.accept_gallery_neighbour(reading, outcome)
            }
            Message::SidebarLocationsLoaded(sidebar_locations) => {
                self.accept_sidebar_locations(sidebar_locations)
            }
            Message::SidebarDevicesLoaded(devices) => self.accept_sidebar_devices(devices),
            Message::StorageChanged => Task::batch([
                self.refresh_sidebar_devices(),
                self.refresh_network_mount_states(),
            ]),
            Message::SidebarDevicePressed(id) => self.handle_sidebar_device_pressed(id),
            Message::SidebarDeviceMiddlePressed(pane_id, id) => {
                self.handle_sidebar_device_middle_pressed(pane_id, id)
            }
            Message::SidebarDeviceActionSelected(id, action) => {
                self.perform_sidebar_device_action(id, action)
            }
            Message::SidebarDeviceActionFinished(id, result) => {
                self.accept_sidebar_device_action_finished(&id, result)
            }
            Message::EncryptedUnlock(message) => self.handle_encrypted_unlock_message(message),
            Message::NetworkAddress(message) => self.handle_network_address_message(message),
            Message::NetworkNeighborhood(message) => {
                self.handle_network_neighborhood_message(message)
            }
            Message::AdminFolder(message) => self.handle_admin_folder_message(message),
            Message::Shelf(message) => self.handle_shelf_message(message),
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
            Message::SelectionTraitsComputed(computed) => {
                self.accept_selection_traits(computed);
                Task::none()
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
            Message::FileOperationFlushing(task_id) => {
                self.operation_queue.start_flushing(task_id);
                Task::none()
            }
            Message::FileOperationSpaceShortage { task_id, shortage } => {
                self.accept_space_shortage(task_id, shortage)
            }
            Message::SpaceShortageAnswered(answer) => self.answer_space_shortage(answer),
            Message::FileOperationMovesRenamed { moves } => {
                self.accept_file_operation_moves_renamed(moves)
            }
            Message::HistoryReplayAdvanced(advance) => self.accept_replay_advance(*advance),
            Message::PathsMigrated(migrations) => self.migrate_completed_paths(&migrations),
            Message::FileOperationFinished(task_id, finished) => {
                self.accept_file_operation_finished(task_id, *finished)
            }
            Message::StateDatabaseChanged => Task::batch([
                self.reread_user_preferences_command(),
                self.reread_folder_displays_command(),
            ]),
            Message::StoredUserPreferencesRead(read) => self.accept_stored_user_preferences(read),
            Message::FolderDisplay(message) => self.update_folder_display(message),
            Message::EditArticleRequested(path) => self.edit_articles(vec![path], None),
            Message::ArticleOpened => {
                self.articles_open += 1;
                Task::none()
            }
            Message::ArticleClosed => {
                self.articles_open -= 1;
                Task::none()
            }
            Message::ArticleRefused(path, reason) => {
                self.articles_open -= 1;
                self.show_global_error(article_refusal(&path, &reason));
                Task::none()
            }
            Message::DesktopNotificationPublished(outcome) => {
                self.accept_desktop_notification_published(outcome)
            }
            Message::FileOperationIndicatorPressed => {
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
            Message::FileOperationDetailsCopyRequested(task_id) => self
                .operation_queue
                .tasks()
                .iter()
                .find(|task| task.id == task_id)
                .map(crate::operation_queue_display::file_operation_copy_text)
                .map(|text| Task::write_clipboard(ClipboardTarget::Standard, text))
                .unwrap_or_else(Task::none),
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
            Message::FolderPhotosSeen(seen) => self.accept_folder_photos(seen),
            Message::PhotoShapesRead(read) => {
                self.accept_photo_shapes(&read);
                Task::none()
            }
            Message::FolderStylesRead(read) => {
                self.folder_styles.accept(read);
                Task::none()
            }
            Message::GitStatus(message) => self.handle_git_status_message(message),
            Message::FileMenuOpened => self.read_menu_tags(),
            Message::MenuTargeted(pane_id, column, chosen) => {
                self.point_menu_at(pane_id, column, chosen)
            }
            Message::FileMenuActed => {
                self.keep_menu_target();
                Task::none()
            }
            Message::FileMenuClosed => self.restore_choice_before_menu(),
            Message::Tags(message) => self.handle_tag_message(message),
            Message::ListDirectoryToggled(pane_id, path) => {
                self.toggle_list_directory(pane_id, path)
            }
            Message::ListSelectionChosen(pane_id, chosen) => {
                self.choose_list_selection(pane_id, chosen)
            }
            Message::Dropped(target, dropped, origin) => self.accept_drop(target, dropped, origin),
            Message::DroppedPathsRead(target, read) => self.accept_dropped_paths(target, read),
            Message::PaneReloadRequested(pane_id) => self.reload_pane(pane_id),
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
            Message::SplitShareDragged(share) => {
                self.drag_split_share(share);
                Task::none()
            }
            Message::SplitShareChosen(share) => self.choose_split_share(share),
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
            Message::ColumnMarked(pane_id, directory, chosen) => {
                self.mark_in_column(pane_id, directory, chosen)
            }
            Message::ColumnChoiceSettled(pane_id, directory) => {
                self.open_settled_column(pane_id, directory)
            }
            Message::BlankDoubleClicked(pane_id) => self.run_blank_double_click(pane_id),
            Message::GridShown(pane_id, items, motion) => {
                self.note_pane_scroll_motion(pane_id, motion);
                self.show_grid_items(pane_id, items)
            }
            Message::ListSortColumnChosen(pane_id, column) => {
                self.activate_pane(pane_id);
                self.select_list_sort_column(pane_id, column)
            }
            Message::ListColumnMoved(column, next) => self.move_list_column(column, next),
            Message::ListColumnVisibilityToggled(column) => {
                self.toggle_list_column_visibility(column)
            }
            Message::ListDirectorySummaryLoaded(request, outcome) => {
                self.accept_list_directory_summary(request, outcome)
            }
            Message::EntryHovered(pane_id, path) => {
                if pane_id == self.active_pane_id() {
                    self.handle_entry_hovered(path)
                } else {
                    Task::none()
                }
            }
            Message::EntryHoverCleared(pane_id, path) => {
                if pane_id == self.active_pane_id() {
                    self.handle_entry_hover_cleared(path)
                } else {
                    Task::none()
                }
            }
            Message::SidebarBookmarkAddRequested(path) => self.add_sidebar_bookmark(path),
            Message::SidebarBookmarkDeleteRequested(path) => self.delete_sidebar_bookmark(path),
            Message::SidebarArranged(arrangement) => self.arrange_sidebar(arrangement),
            Message::SidebarSectionFoldToggled(section) => {
                self.user_config.sidebar_folded.toggle(section);
                self.persist_user_preferences_command()
            }
            Message::SmartFolderOpened(query) => self.open_smart_folder(&query),
            Message::SmartFolderRemoved(query) => self.remove_smart_folder(&query),
            Message::RightDock(message) => self.handle_right_dock_message(message),
            Message::Toolbar(message) => self.handle_toolbar_message(message),
            Message::InfoPanel(message) => self.handle_info_panel_message(message),
            Message::DockHover(message) => self.handle_dock_hover_message(message),
            Message::FolderTree(message) => self.handle_folder_tree_message(message),
            Message::UndoFileOperations(count) => self.undo_file_operations(count),
            Message::TerminalPanel(message) => self.handle_terminal_panel_message(message),
            Message::PointerDragged(position) => {
                self.move_pointer(position);
                Task::none()
            }
            Message::KeyboardModifiersChanged(modifiers) => {
                self.keyboard_modifiers = modifiers;
                Task::none()
            }
            Message::KeyboardKeyPressed {
                key,
                modified_key,
                modifiers,
            } => self.handle_keyboard_key_pressed(key, modified_key, modifiers),
            Message::DuplicatesFound { folder, copies } => {
                self.accept_duplicates_found(folder, copies)
            }
            Message::SidesCompared(compared) => self.accept_compared_sides(*compared),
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
            Message::PointerDropped => self.release_pointer(),
            Message::GlobalErrorNotificationDismissed(generation) => {
                self.dismiss_global_error_notification(generation);
                Task::none()
            }
            Message::UndoOfferPassed(revision) => {
                self.withdraw_undo_offer(revision);
                Task::none()
            }
            Message::DismissFloating => self.dismiss_floating(),
            Message::ArchiveCreation(message) => self.handle_archive_creation_message(message),
            Message::Convert(message) => self.handle_convert_message(message),
            Message::Launcher(message) => self.handle_launcher_message(message),
            Message::IconPickerRequested(used_for) => self.open_icon_picker(used_for),
            Message::IconPicker(message) => self.handle_icon_picker_message(message),
            Message::Program(message) => self.handle_program_message(message),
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
            Message::DeleteSelectedPermanently => self.delete_selected_permanently(),
            Message::ContextMenuPreviewExpansionChanged(expansion) => {
                self.update_context_menu_preview_expansion(expansion)
            }
            Message::DestructiveActionConfirmed => self.confirm_destructive_action(),
            Message::DestructiveActionCanceled => self.cancel_destructive_action(),
            Message::AuxiliaryWindowCloseRequested(window) => self.close_auxiliary_window(window),
            Message::MainWindowLaidOut(size) => self.accept_main_window_layout_size(size),
            Message::AuxiliaryWindowResized(window, width, height) => {
                self.handle_auxiliary_window_resized(window, width, height)
            }
            Message::WindowFocused(window) => self.handle_window_focused(window),
            Message::WindowUnfocused(window) => self.handle_window_unfocused(window),
            Message::SideWindowFocused(window) => {
                self.handle_side_window_focused(window);
                Task::none()
            }
            Message::SideWindowUnfocused(window) => {
                self.handle_side_window_unfocused(window);
                Task::none()
            }
            Message::MainWindowPressed => self.handle_main_window_pressed(),
            Message::AddressEditingRequested(pane_id) => self.begin_address_editing(pane_id),
            Message::CrumbFoldersOpened(parent, here) => self.open_crumb_folders(parent, here),
            Message::CrumbFoldersRead(parent, folders) => {
                self.accept_crumb_folders(parent, folders);
                Task::none()
            }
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
            Message::SearchInputChanged(value) => self.update_search_input(value),
            Message::SearchInputStabilized(request) => {
                self.accept_search_input_stabilization(request)
            }
            Message::SearchSubmitted => self.submit_search_input(),
            Message::SearchInputFocusChanged(focused) => {
                self.accept_search_input_focus(focused);
                Task::none()
            }
            Message::SearchHistoryKeywordSelected(keyword) => {
                self.select_search_history_keyword(keyword)
            }
            Message::SearchHistoryKeywordRemoved(keyword) => {
                self.remove_search_history_keyword(&keyword)
            }
            Message::SearchHistoryCleared => self.clear_search_history(),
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
            Message::SearchDirectoryBatchLoaded(run, found) => {
                self.accept_directory_search_batch(run, found)
            }
            Message::SearchDirectoryFinished(run, completion) => {
                self.accept_directory_search_finished(run, completion)
            }
            Message::SearchOpenContainingDirectory(path) => {
                self.open_search_containing_directory(path)
            }
            Message::LookedAt(looked) => self.accept_look(looked),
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
            Message::SystemLookChanged(system) => {
                crate::startup_trace::mark_once("system_mode_received");
                self.application_theme.replace_system(system);
                Task::none()
            }
            Message::SystemIconThemeChanged(theme) => {
                self.system_icon_theme = Some(theme);
                self.list_pickable_icons()
            }
            Message::IconThemeWanted => {
                self.icon_theme_wanted = true;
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
            Message::AccentColorSelected(accent) => self.select_accent_color(accent),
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
            Message::ApplicationShutdownPersisted(_) => Task::none(),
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
            Message::SettingSought(destination) => self.open_settings_page(destination),
            Message::SideWindowClosed(window) => self.close_side_window(window),
            Message::SideWindowKey(window, press) => self.side_window_key(window, press),
            Message::SettingsSubpageOpened(subpage) => self.select_settings_subpage(subpage),
            Message::SettingsSubpageClosed => self.close_settings_subpage(),
            Message::AboutRepositoryLinkPressed => {
                crate::commands::open_web_page_command(crate::commands::REPOSITORY_URL.to_owned())
            }
            Message::TroubleshootingInfoCopyRequested => self.copy_troubleshooting_info(),
            Message::TroubleshootingInfoGathered(text) => {
                self.finish_troubleshooting_info_copy(text)
            }
            Message::WebPageOpened(Ok(())) => {
                self.retract_global_error(GlobalErrorSource::Launch);
                Task::none()
            }
            Message::WebPageOpened(Err(error)) => {
                self.show_global_error_from(GlobalErrorSource::Launch, error);
                Task::none()
            }
            Message::Update(message) => self.update_updates(message),
            Message::ContextMenuSettingsPageSelected(page) => {
                self.select_context_menu_settings_page(page)
            }
            Message::ContextMenuSettingsItemToggled { page, index } => {
                self.toggle_context_menu_settings_item(page, index)
            }
            Message::ContextMenuSettingsItemMoved { page, from, to } => {
                self.move_context_menu_settings_item(page, from, to)
            }
            Message::ContextMenuButtonsChanged { page, buttons } => {
                self.user_config.context_menus.set_buttons(page, buttons);
                self.persist_user_preferences_command()
            }
            Message::ContextMenuButtonNamesToggled(named) => {
                self.user_config.context_menus.button_names = named;
                self.persist_user_preferences_command()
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
            Message::WindowTransparencyChanged(transparency) => {
                self.user_config.window_transparency = transparency;
                Task::none()
            }
            Message::CornerRoundnessChanged(roundness) => {
                self.user_config.corner_roundness = roundness;
                Task::none()
            }
            Message::WindowStyleSettled => self.persist_user_preferences_command(),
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
            Message::GpuUseSelected(gpu_use) => self.select_gpu_use(gpu_use),
            Message::HandPointerOnControlsToggled => self.toggle_hand_pointer_on_controls(),
            Message::AnimationsToggled => self.toggle_animations(),
            Message::SearchContentIndexingToggled => self.toggle_search_content_indexing(),
            Message::PreviewSizeLimitInputChanged(kind_index, value) => {
                self.update_preview_size_limit_input(kind_index, value)
            }
            Message::PreviewSizeLimitInputCommitted(kind_index) => {
                self.commit_preview_size_limit_input(kind_index)
            }
            Message::PreviewAutoCloseSelected(auto_close) => {
                self.user_config.preview_auto_close = auto_close;
                self.persist_user_preferences_command()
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
            Message::ShortcutHelp(message) => self.handle_shortcut_help_message(message),
            Message::InstalledFontsRead(fonts) => self.accept_installed_fonts(fonts),
            Message::InstalledTerminalsRead(terminals) => {
                self.installed_terminals = terminals;
                Task::none()
            }
            Message::FontSelected(role, family) => self.select_font(role, family),
            Message::TextSizeSelected(text_size) => self.select_text_size(text_size),
            Message::ViewDensityWheel(view_mode, delta) => {
                self.handle_view_density_wheel(view_mode, delta)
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
            Message::TabPulled(pane_id, tab_id, position) => {
                self.pull_tab(pane_id, tab_id, position);
                Task::none()
            }
            Message::TabPulledBack => {
                self.pulled_tab = None;
                Task::none()
            }
            Message::TabPullDropped => self.drop_pulled_tab(),
            Message::TabChosen(pane_id, tab_id) => {
                self.activate_pane(pane_id);
                Task::batch([self.commit_rename_if_active(), self.select_tab(tab_id)])
            }
            Message::TabMoved(pane_id, moved, onto) => self.move_tab_onto(pane_id, moved, onto),
            Message::TabCloseRequested(pane_id, tab_id) => {
                self.activate_pane(pane_id);
                self.close_tab(tab_id)
            }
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
                self.navigate_to(archive, NavigationMode::RecordHistory)
            }
            Message::TrashOpened => Task::batch([
                self.commit_rename_if_active(),
                self.open_trash_view(NavigationMode::RecordHistory),
            ]),
            Message::AddressInputBlurred(pane_id) => {
                if self
                    .address_editing
                    .as_ref()
                    .is_some_and(|editing| editing.pane_id == pane_id)
                {
                    self.cancel_address_editing();
                }
                Task::none()
            }
            Message::RenameInputChanged(value) => self.apply_rename_input_change(value),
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
            Message::EmptyTrashRequested => crate::commands::check_trash_for_emptying_command(),
            Message::TrashCheckedForEmptying(has_entries) => {
                self.ask_to_empty_trash(has_entries);
                Task::none()
            }
            Message::CopySelected => self.copy_selected(),
            Message::DuplicateSelected => self.duplicate_selected(),
            Message::NewFolderFromSelection => self.new_folder_from_selection(),
            Message::CopyPathSelected => self.copy_selected_path_text(),
            Message::CreateSymlinkSelected => self.create_symlinks_for_selection(),
            Message::MoveSelected => self.move_selected(),
            Message::PastePending => self.paste_pending(),
            Message::DesktopClipboardReadFinished {
                paste_target,
                content,
            } => self.accept_desktop_clipboard_paste(paste_target, content),
            // 备好了：再画一遍，标上已复制、已剪切。
            Message::ClipboardBatchPrepared => Task::none(),
            Message::ClipboardFileCreated(result) => self.accept_clipboard_file_created(result),
            Message::DesktopActivationReceived(event) => self.receive_desktop_activation(event),
            Message::DesktopActivationRuntimeFailed(error) => {
                self.accept_desktop_activation_runtime_failure(error)
            }
            Message::FileDropOperationSelected(operation) => {
                self.apply_file_drop_operation(operation)
            }
            Message::FileDropCancelled => self.cancel_file_drop(),
            Message::LandingPlanned(planned) => self.accept_landing(*planned),
            Message::ResultsLocated(located) => self.accept_located_results(*located),
            Message::FocusedEntryRemoved { gone, next } => {
                self.accept_focus_after_removal(gone, next)
            }
            Message::OperationPlanned(planned) => self.accept_planned_operation(*planned),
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
mod theme_selection_tests;
