use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::task::Task;

use super::FileBrowser;
use crate::commands::load_expanded_directory_command;
use crate::list_view::LIST_HEADER_HEIGHT;
use crate::model::{
    BrowserPaneId, BrowserViewMode, ExpandedDirectory, ExpandedDirectoryStatus, FileGroupingMode,
    Message,
};
use crate::thumbnail_cache::ColumnViewport;
use bennu_theme::virtual_range::vertical_scroll_delta_to_reveal;

const LIST_DIRECTORY_ANIMATION_STEP: f32 = 0.18;

impl FileBrowser {
    /// 选择文件分组维度:只写全局配置并持久化。分组是纯视图概念,
    /// 视图层下次渲染自然重算,绝不触碰目录加载生命周期(不重扫)。
    pub(super) fn select_file_grouping_mode(&mut self, mode: FileGroupingMode) -> Task<Message> {
        if self.user_config.file_grouping == mode {
            return Task::none();
        }
        self.user_config.file_grouping = mode;
        self.hovered_grouping_rail_pane = None;
        self.clamp_visible_pane_viewports();
        Task::batch([self.persist_user_preferences_command()])
    }

    pub(super) fn select_browser_view_mode(
        &mut self,
        pane_id: BrowserPaneId,
        view_mode: BrowserViewMode,
    ) -> Task<Message> {
        self.activate_pane(pane_id);
        if self.tab().chosen_view_mode() == view_mode {
            return Task::none();
        }

        // 下面的过渡都按实际显示方式算：回收站里在列表和分栏之间换，显示不变，只记下选择。
        let previous_mode = self.tab().view_mode();
        let shown_mode = self.tab().view_mode_when_chosen(view_mode);
        if previous_mode == BrowserViewMode::Icons || shown_mode == BrowserViewMode::Icons {
            self.retain_direct_entry_selection();
        }
        let transition_command = match (previous_mode, shown_mode) {
            (BrowserViewMode::Columns, BrowserViewMode::List) => {
                self.sync_expanded_directories_to_open_columns();
                Task::none()
            }
            (BrowserViewMode::List, BrowserViewMode::Columns) => {
                self.sync_open_column_directory_to_list_selection()
            }
            (BrowserViewMode::Icons, BrowserViewMode::Columns)
                if self.selected_is_direct_entry() =>
            {
                self.sync_open_column_directory_to_list_selection()
            }
            _ => Task::none(),
        };
        self.tab_mut().choose_view_mode(view_mode);
        self.hovered_entry = None;
        self.clear_list_header_hover_in_pane(pane_id);
        self.cursor_paste_directory = None;
        self.clear_column_interaction_context();
        self.cancel_file_drag_interaction();
        self.pending_keyboard_column_focus = None;
        self.column_resize_drag = None;
        self.file_entry_bounds.clear();
        self.user_config.browser_view_mode = view_mode;
        self.follow_terminal_panel_directory();
        let (list_metadata_command, list_directory_summary_command) =
            if shown_mode == BrowserViewMode::List {
                (
                    self.schedule_visible_directory_metadata(
                        pane_id,
                        Some(self.list_demand_viewport_after_view_switch()),
                    ),
                    self.schedule_visible_list_directory_summaries_for_pane(pane_id),
                )
            } else {
                (Task::none(), Task::none())
            };
        self.clamp_pane_viewports(&[pane_id]);
        Task::batch([
            transition_command,
            list_metadata_command,
            list_directory_summary_command,
            self.persist_user_preferences_command(),
            self.schedule_thumbnail_refresh(),
            self.request_browser_session_save(),
        ])
    }

    /// 切到 List 后列表的真实起始视口:有可计算的主选中项时是露出它的那个位置
    /// (列表头一次排出来会滚到它,位置要到那时才报告,落点只能在此同步推算),否则从顶部开始。
    /// 不能沿用 `column_viewports` 记录:切换瞬间该键下还是多栏当前列
    /// 的滚动偏移,按它取 demand 范围会漏掉列表首屏行的元数据。
    fn list_demand_viewport_after_view_switch(&self) -> ColumnViewport {
        let geometry =
            crate::list_view::ListGeometry::for_level(self.user_config.list_view_density);
        let pane_id = self.active_pane_id();
        let anchor = self.tab().selected.as_ref().and_then(|path| {
            // 列表渲染的是"真实条目+传输占位+状态行"的合并行流,reveal
            // 落点必须按同一条流推算,占位行在选中项上方时不漏算。
            let pane = self.pane_view(pane_id)?;
            let (item_offset, item_height) =
                crate::transfer_placeholder_view::list_row_layout(self, pane, geometry.row_height)
                    .vertical_bounds(pane, path, LIST_HEADER_HEIGHT)?;
            Some(reveal_target_y(
                self.pane().list_viewport.as_ref(),
                item_offset,
                item_height,
            ))
        });
        ColumnViewport {
            offset_y: anchor.unwrap_or(0.0).max(0.0),
            height: self.main_window_height,
        }
    }

    /// 窗格内容高度或视口高度变了（条目集合替换/增量/展开目录内容变化/
    /// 路径迁移、窗口与窗格尺寸、密度、分组）之后，记录的滚动偏移可能超过
    /// 新内容可支撑的最大偏移，虚拟列表按旧偏移算出的可见区间落在内容之外，
    /// 渲染出整屏空白（"列表内容消失"）。引起变化的转换在返回前调用它，
    /// 把记着的越界视口收到内容尾部（画面上的滚动区自己收，这里收的是取缩略图、补信息按的那份）。
    pub(super) fn clamp_visible_pane_viewports(&mut self) {
        self.clamp_pane_viewports(&self.pane_layout.visible_pane_ids());
    }

    pub(super) fn clamp_pane_viewports(&mut self, pane_ids: &[BrowserPaneId]) {
        #[derive(Debug)]
        enum Reclamp {
            List {
                pane_id: BrowserPaneId,
                viewport: ColumnViewport,
            },
            Column {
                pane_id: BrowserPaneId,
                directory: PathBuf,
                viewport: ColumnViewport,
            },
        }

        let mut pending = Vec::new();
        for &pane_id in pane_ids {
            let Some(pane) = self.pane_view(pane_id) else {
                continue;
            };
            match pane.view_mode {
                BrowserViewMode::List => {
                    let Some(viewport) = pane.list_viewport else {
                        continue;
                    };
                    let geometry = crate::list_view::ListGeometry::for_level(
                        self.user_config.list_view_density,
                    );
                    // 与列表渲染同流:真实条目+传输占位+展开状态行。
                    let content_height = LIST_HEADER_HEIGHT
                        + crate::transfer_placeholder_view::list_row_layout(
                            self,
                            pane,
                            geometry.row_height,
                        )
                        .content_height();
                    let max_offset = (content_height - viewport.height).max(0.0);
                    if viewport.offset_y > max_offset {
                        pending.push(Reclamp::List {
                            pane_id,
                            viewport: ColumnViewport {
                                offset_y: max_offset,
                                height: viewport.height,
                            },
                        });
                    }
                }
                BrowserViewMode::Columns => {
                    let geometry = crate::three_column_view::ColumnGeometry::for_level(
                        self.user_config.columns_view_density,
                    );
                    for directory in crate::three_column_view::column_directories_for_pane(pane) {
                        let Some(viewport) = pane.column_viewports.get(&directory).copied() else {
                            continue;
                        };
                        // 内容高必须与栏实际排出的高度完全一致:本函数每个动画帧
                        // 都跑,估小了会把停在真实底部的视口一帧帧往回拉,滚到底
                        // 时画面来回弹。传输占位计入行数。
                        let merged_count =
                            crate::transfer_placeholder_view::column_transfer_item_count(
                                self, pane, &directory,
                            );
                        let content_height = geometry.content_height(merged_count);
                        let max_offset = (content_height - viewport.height).max(0.0);
                        if viewport.offset_y > max_offset {
                            pending.push(Reclamp::Column {
                                pane_id,
                                directory,
                                viewport: ColumnViewport {
                                    offset_y: max_offset,
                                    height: viewport.height,
                                },
                            });
                        }
                    }
                }
                // 图标网格看得见哪几格由网格自己报，这里没有记着的位置。
                BrowserViewMode::Icons => {}
            }
        }

        for reclamp in pending {
            match reclamp {
                Reclamp::List { pane_id, viewport } => {
                    if let Some(pane) = self.pane_by_id_mut(pane_id) {
                        pane.list_viewport = Some(viewport);
                    }
                }
                Reclamp::Column {
                    pane_id,
                    directory,
                    viewport,
                } => {
                    if let Some(pane) = self.pane_by_id_mut(pane_id) {
                        pane.column_viewports.insert(directory, viewport);
                    }
                }
            }
        }
    }

    pub(super) fn retain_direct_entry_selection(&mut self) {
        self.tab_mut().retain_direct_entry_selection();
    }

    fn selected_is_direct_entry(&self) -> bool {
        let tab = self.tab();
        tab.selected
            .as_ref()
            .is_some_and(|selected| tab.entries.iter().any(|entry| entry.path() == *selected))
    }

    pub(super) fn list_directory_animation_is_active(&self) -> bool {
        self.panes.iter().flat_map(|pane| &pane.tabs).any(|tab| {
            tab.expanded_directories
                .values()
                .any(expanded_directory_is_animating)
        })
    }

    pub(super) fn advance_list_directory_animations(&mut self) -> Task<Message> {
        for tab in self.panes.iter_mut().flat_map(|pane| &mut pane.tabs) {
            advance_expanded_directories(&mut tab.expanded_directories);
        }
        Task::none()
    }

    pub(super) fn toggle_list_directory(
        &mut self,
        pane_id: BrowserPaneId,
        path: PathBuf,
    ) -> Task<Message> {
        self.activate_pane(pane_id);
        self.toggle_list_directory_for_path(path)
    }

    fn toggle_list_directory_for_path(&mut self, path: PathBuf) -> Task<Message> {
        if !self.entry_acts_as_directory(&path) {
            return Task::none();
        }

        if self
            .tab()
            .expanded_directories
            .get(&path)
            .is_some_and(|expanded| expanded.is_expanded && !expanded.is_collapsing)
        {
            return self.collapse_list_directory(path);
        }

        self.open_list_directory(path)
    }

    fn collapse_list_directory(&mut self, path: PathBuf) -> Task<Message> {
        if let Some(expanded) = self.tab_mut().expanded_directories.get_mut(&path) {
            Self::cancel_expanded_directory_load(expanded);
            expanded.is_collapsing = true;
            expanded.animation_progress = expanded.animation_progress.clamp(0.0, 1.0);
        }
        Task::batch([
            self.schedule_thumbnail_refresh(),
            self.request_browser_session_save(),
        ])
    }

    /// 列表原地展开的入口：点箭头和键盘展开都经过这里。
    fn open_list_directory(&mut self, path: PathBuf) -> Task<Message> {
        if !self.tab().location.expands_entries_in_place() {
            return Task::none();
        }
        if let Some(expanded) = self.tab_mut().expanded_directories.get_mut(&path) {
            expanded.is_expanded = true;
            expanded.is_collapsing = false;
            expanded.animation_progress = expanded.animation_progress.clamp(0.0, 1.0);
            return Task::batch([
                self.schedule_thumbnail_refresh(),
                self.request_browser_session_save(),
            ]);
        }

        let mut expanded = ExpandedDirectory {
            entries: Default::default(),
            listing_source: None,
            status: ExpandedDirectoryStatus::Loading,
            is_expanded: true,
            is_collapsing: false,
            animation_progress: 0.0,
            load_generation: 0,
            load_cancel: None,
            directory_order_phase: crate::model::DirectoryOrderPhase::Ready {
                field: file_core::SortField::Name,
                direction: file_core::SortDirection::Ascending,
            },
        };
        let (request, cancellation) = Self::next_expanded_directory_load_request(
            self.active_pane_id(),
            path.clone(),
            &mut expanded,
        );
        self.tab_mut().expanded_directories.insert(path, expanded);
        Task::batch([
            load_expanded_directory_command(
                request,
                self.listing_options(self.active_pane_id()),
                cancellation,
            ),
            self.schedule_thumbnail_refresh(),
            self.request_browser_session_save(),
        ])
    }

    fn sync_expanded_directories_to_open_columns(&mut self) {
        let retained_paths = crate::three_column_view::column_directories(self)
            .into_iter()
            .filter(|path| self.tab().current_directory() != Some(path.as_path()))
            .collect::<HashSet<_>>();
        self.tab_mut()
            .expanded_directories
            .retain(|path, expanded| {
                if retained_paths.contains(path) {
                    expanded.is_expanded = true;
                    expanded.is_collapsing = false;
                    expanded.animation_progress = 1.0;
                    return true;
                }
                Self::cancel_expanded_directory_load(expanded);
                false
            });
    }

    fn sync_open_column_directory_to_list_selection(&mut self) -> Task<Message> {
        let selected = self.tab().selected.clone();
        let selected_is_directory = selected
            .as_deref()
            .map(|path| self.entry_acts_as_directory(path));
        match (selected, selected_is_directory) {
            (Some(path), Some(true)) => {
                let command = self.open_column_for_directory(path);
                self.sync_expanded_directories_to_open_columns();
                command
            }
            (Some(path), Some(_)) => {
                self.set_deepest_open_column_directory(path.parent().map(Path::to_path_buf));
                self.sync_expanded_directories_to_open_columns();
                Task::none()
            }
            _ => {
                self.set_deepest_open_column_directory(None);
                self.sync_expanded_directories_to_open_columns();
                Task::none()
            }
        }
    }
}

/// 视口已有记录时做最小滚动揭示；从未记录过视口时把选中项滚到顶部可见。
fn reveal_target_y(viewport: Option<&ColumnViewport>, item_offset: f32, item_height: f32) -> f32 {
    match viewport {
        Some(viewport) => {
            viewport.offset_y
                + vertical_scroll_delta_to_reveal(
                    viewport.offset_y,
                    viewport.height,
                    item_offset,
                    item_height,
                )
        }
        None => item_offset,
    }
}

fn expanded_directory_is_animating(expanded: &ExpandedDirectory) -> bool {
    (expanded.is_expanded && !expanded.is_collapsing && expanded.animation_progress < 1.0)
        || expanded.is_collapsing
}

fn advance_expanded_directories(
    expanded_directories: &mut std::collections::HashMap<PathBuf, ExpandedDirectory>,
) {
    for expanded in expanded_directories.values_mut() {
        if expanded.is_collapsing {
            expanded.animation_progress =
                (expanded.animation_progress - LIST_DIRECTORY_ANIMATION_STEP).max(0.0);
            if expanded.animation_progress <= f32::EPSILON {
                expanded.is_expanded = false;
                expanded.is_collapsing = false;
            }
        } else if expanded.is_expanded && expanded.animation_progress < 1.0 {
            expanded.animation_progress =
                (expanded.animation_progress + LIST_DIRECTORY_ANIMATION_STEP).min(1.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::model::BrowserLocation;
    use file_core::{DirectoryEntry, EntryMetadata, FileKind};

    /// 目录重扫落地：内容换成 `count` 个条目。
    fn land_scan(browser: &mut FileBrowser, root: &Path, count: usize) {
        let request = browser.next_directory_load_request(root.to_path_buf());
        let entries = (0..count)
            .map(|index| test_entry(root.join(format!("item-{index}"))))
            .collect();
        drop(browser.accept_complete_directory_fixture(
            request,
            file_core::DirectoryScan {
                path: root.to_path_buf(),
                entries,
                skipped: Vec::new(),
            },
        ));
    }

    fn test_entry(path: PathBuf) -> DirectoryEntry {
        DirectoryEntry::new(path, FileKind::File, EntryMetadata::default(), false)
    }

    #[test]
    fn visible_column_count_selection_normalizes_to_configured_range() {
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());

        drop(browser.select_visible_column_count(2));
        assert_eq!(browser.user_config.visible_column_count, 3);

        drop(browser.select_visible_column_count(99));
        assert_eq!(browser.user_config.visible_column_count, 5);

        drop(browser.select_visible_column_count(4));
        assert_eq!(browser.user_config.visible_column_count, 4);
    }

    #[test]
    fn list_viewport_offset_is_reclamped_when_entries_shrink_below_it() {
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        let root = PathBuf::from("/workspace");
        browser.tab_mut().location = BrowserLocation::Directory(root.clone());
        browser.tab_mut().choose_view_mode(BrowserViewMode::List);
        browser.tab_mut().entries = (0..500)
            .map(|index| test_entry(root.join(format!("item-{index}"))))
            .collect::<Vec<_>>()
            .into();
        browser.pane_mut().list_viewport = Some(ColumnViewport {
            offset_y: 22000.0,
            height: 800.0,
        });

        // 关闭"显示隐藏文件"后重扫落地,条目骤减:滚动偏移仍停在旧内容的底部。
        land_scan(&mut browser, &root, 5);

        let clamped = browser
            .pane()
            .list_viewport
            .expect("viewport stays recorded");
        // 新内容(5 行 + 表头)不足一屏,合法偏移只有 0;保持 22000 会让
        // 虚拟列表渲染出整屏空白。
        assert_eq!(clamped.offset_y, 0.0);
    }

    #[test]
    fn columns_viewport_offset_is_reclamped_when_entries_shrink_below_it() {
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        let root = PathBuf::from("/workspace");
        browser.tab_mut().location = BrowserLocation::Directory(root.clone());
        browser.tab_mut().choose_view_mode(BrowserViewMode::Columns);
        browser.tab_mut().entries = (0..200)
            .map(|index| test_entry(root.join(format!("item-{index}"))))
            .collect::<Vec<_>>()
            .into();
        browser.pane_mut().column_viewports.insert(
            root.clone(),
            ColumnViewport {
                offset_y: 8000.0,
                height: 600.0,
            },
        );

        // 关闭"显示隐藏文件"后栏条目骤减,旧偏移落在内容之外,
        // 对应首栏显示尾部条目、其余栏空白的截图症状。
        land_scan(&mut browser, &root, 5);

        let clamped = browser
            .pane()
            .column_viewports
            .get(&root)
            .expect("viewport stays recorded");
        assert_eq!(clamped.offset_y, 0.0);
    }

    #[test]
    fn list_viewport_within_new_content_is_left_untouched() {
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        let root = PathBuf::from("/workspace");
        browser.tab_mut().location = BrowserLocation::Directory(root.clone());
        browser.tab_mut().choose_view_mode(BrowserViewMode::List);
        browser.tab_mut().entries = (0..500)
            .map(|index| test_entry(root.join(format!("item-{index}"))))
            .collect::<Vec<_>>()
            .into();
        browser.pane_mut().list_viewport = Some(ColumnViewport {
            offset_y: 4600.0,
            height: 800.0,
        });

        land_scan(&mut browser, &root, 500);

        let viewport = browser
            .pane()
            .list_viewport
            .expect("viewport stays recorded");
        // 合法偏移不得被自愈误改(内容 500 行 × 46px 远超 4600+800)。
        assert_eq!(viewport.offset_y, 4600.0);
    }

    #[test]
    fn animation_frames_reclamp_viewports_to_the_shrinking_content() {
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        let root = PathBuf::from("/workspace");
        browser.tab_mut().location = BrowserLocation::Directory(root.clone());
        browser.tab_mut().choose_view_mode(BrowserViewMode::List);
        browser.tab_mut().entries = (0..5)
            .map(|index| test_entry(root.join(format!("item-{index}"))))
            .collect::<Vec<_>>()
            .into();
        browser.pane_mut().list_viewport = Some(ColumnViewport {
            offset_y: 22000.0,
            height: 800.0,
        });

        // 终端面板收起、标签栏出现、列表折叠这些动画都改变内容或视口高度，
        // 逐帧推进时视口跟着收。
        drop(browser.advance_window_animation_frame());

        assert_eq!(browser.pane().list_viewport.unwrap().offset_y, 0.0);
    }

    /// 回归：滚动动画每帧都会重钉视口；停在栏真实底部的偏移必须原样保留，
    /// 只有越过真实底部才收回到真实底部，否则滚到底时画面来回弹。
    #[test]
    fn animation_frames_keep_a_column_viewport_parked_at_the_real_bottom() {
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        let root = PathBuf::from("/workspace");
        browser.tab_mut().location = BrowserLocation::Directory(root.clone());
        browser.tab_mut().choose_view_mode(BrowserViewMode::Columns);
        browser.tab_mut().entries = (0..200)
            .map(|index| test_entry(root.join(format!("item-{index}"))))
            .collect::<Vec<_>>()
            .into();
        let geometry = crate::three_column_view::ColumnGeometry::for_level(
            browser.user_config.columns_view_density,
        );
        let viewport_height = 600.0;
        let real_bottom = geometry.content_height(200) - viewport_height;

        for (offset_y, expected) in [
            (real_bottom, real_bottom),
            (real_bottom + 40.0, real_bottom),
        ] {
            browser.pane_mut().column_viewports.insert(
                root.clone(),
                ColumnViewport {
                    offset_y,
                    height: viewport_height,
                },
            );
            drop(browser.advance_window_animation_frame());
            assert_eq!(browser.pane().column_viewports[&root].offset_y, expected);
        }
    }

    #[test]
    fn selecting_file_grouping_updates_config_without_touching_directory_loading() {
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        browser.tab_mut().choose_view_mode(BrowserViewMode::List);
        browser.tab_mut().directory_collection_phase =
            crate::model::DirectoryCollectionPhase::Ready;
        let load_generation_before = browser.pane().directory_load_generation;
        let collection_phase_before = browser.tab().directory_collection_phase;

        drop(
            browser.update(crate::model::Message::FileGroupingModeSelected(
                crate::model::FileGroupingMode::Kind,
            )),
        );

        assert_eq!(
            browser.user_config.file_grouping,
            crate::model::FileGroupingMode::Kind
        );
        // 分组是纯视图概念:目录加载代数与收集阶段必须原封不动。
        assert_eq!(
            browser.pane().directory_load_generation,
            load_generation_before
        );
        assert_eq!(
            browser.tab().directory_collection_phase,
            collection_phase_before
        );
        // 选择即走用户偏好持久化出口(与视图模式切换同一通道)。
        assert!(browser.user_preferences_save_in_flight);

        // 重复选择同一维度不产生新的持久化写请求。
        drop(
            browser.update(crate::model::Message::FileGroupingModeSelected(
                crate::model::FileGroupingMode::Kind,
            )),
        );
        assert!(browser.pending_user_preferences_save.is_none());
    }
}
