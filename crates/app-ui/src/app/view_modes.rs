use std::path::PathBuf;

use crate::task::Task;

use super::FileBrowser;
use crate::list_view::LIST_HEADER_HEIGHT;
use crate::model::{BrowserPaneId, BrowserViewMode, FolderDisplay, Message, RememberedPlace};
use crate::thumbnail_cache::ColumnViewport;
use bennu_theme::virtual_range::vertical_scroll_delta_to_reveal;

impl FileBrowser {
    /// 工具栏、快捷键换视图：正看着的标签换过去，这个文件夹以后也用它。同一个文件夹开在别处的不动：分屏两侧可以
    /// 一边列表一边大图。
    pub(super) fn select_browser_view_mode(
        &mut self,
        pane_id: BrowserPaneId,
        view_mode: BrowserViewMode,
    ) -> Task<Message> {
        self.activate_pane(pane_id);
        if self.tab().chosen_view_mode() == view_mode {
            return Task::none();
        }
        if let Some(place) = RememberedPlace::of_location(&self.tab().location) {
            let display = self.display_of(&place);
            self.remember_display(
                &place,
                FolderDisplay {
                    view_mode,
                    ..display
                },
            );
        }
        let sorts = self.shown_sorts();
        let turned = self.show_tab_as(pane_id, self.tab().id, view_mode);
        // 展开着的文件夹跟谁排也换了：分栏里各用自己的，别的视图里跟着根层。
        Task::batch([
            turned,
            self.relist_resorted(&sorts),
            self.save_folder_displays(),
        ])
    }

    /// 窗格 `pane_id` 里的标签 `tab_id` 原地换一种视图。后台的标签切过去时会重读，这里只换它的状态。
    pub(super) fn show_tab_as(
        &mut self,
        pane_id: BrowserPaneId,
        tab_id: usize,
        view_mode: BrowserViewMode,
    ) -> Task<Message> {
        let is_active_pane = pane_id == self.active_pane_id();
        let pane = self.pane_by_id_mut(pane_id).expect("换的是现在有的窗格");
        let is_shown = pane.active_tab_id == tab_id;
        let tab = pane.tabs.iter_mut().find(|tab| tab.id == tab_id);
        let tab = tab.expect("换的是现在有的标签");
        let left_mode = tab.view_mode();
        tab.turn_to_view_mode(view_mode);
        let shown_mode = tab.view_mode();
        if !is_shown {
            return self.request_browser_session_save();
        }
        let opened = match (is_active_pane, &tab.selected) {
            (true, Some(selected)) if shown_mode == BrowserViewMode::Columns => {
                let selected = selected.clone();
                self.open_column_for_directory(selected)
            }
            _ => Task::none(),
        };
        if is_active_pane {
            self.hovered_entry = None;
            self.cursor_paste_directory = None;
            self.clear_column_interaction_context();
            self.pending_keyboard_column_focus = None;
            self.follow_terminal_panel_directory();
            // 离开了画廊、主窗口里没有别处接着画：大图不留在内存里。
            if left_mode == BrowserViewMode::Gallery && self.preview_spot().is_none() {
                self.clear_main_window_preview();
            }
        }
        let details = match shown_mode {
            BrowserViewMode::List => Task::batch([
                self.schedule_visible_directory_metadata(
                    pane_id,
                    Some(self.list_demand_viewport_after_view_switch(pane_id)),
                ),
                self.schedule_visible_list_directory_summaries_for_pane(pane_id),
            ]),
            BrowserViewMode::Gallery => self.schedule_selected_directory_metadata(pane_id),
            // 平铺、内容要的大小和时间，等它们报了看得见哪几项再读。
            BrowserViewMode::Columns
            | BrowserViewMode::Icons
            | BrowserViewMode::Compact
            | BrowserViewMode::Tiles
            | BrowserViewMode::Content => Task::none(),
        };
        self.clamp_pane_viewports(&[pane_id]);
        Task::batch([
            opened,
            details,
            self.schedule_thumbnail_refresh(),
            self.request_browser_session_save(),
        ])
    }

    /// 切到 List 后列表的真实起始视口:有可计算的主选中项时是露出它的那个位置
    /// (列表头一次排出来会滚到它,位置要到那时才报告,落点只能在此同步推算),否则从顶部开始。
    /// 不能沿用 `column_viewports` 记录:切换瞬间该键下还是多栏当前列
    /// 的滚动偏移,按它取 demand 范围会漏掉列表首屏行的元数据。
    fn list_demand_viewport_after_view_switch(&self, pane_id: BrowserPaneId) -> ColumnViewport {
        let row_height = crate::list_view::list_row_height(self.user_config.list_view_density);
        let anchor = self.pane_tab(pane_id).selected.as_ref().and_then(|path| {
            // 列表渲染的是"真实条目+传输占位+状态行"的合并行流,reveal
            // 落点必须按同一条流推算,占位行在选中项上方时不漏算。
            let pane = self.pane_view(pane_id)?;
            let (item_offset, item_height) =
                crate::transfer_placeholder_view::list_row_layout(self, pane, row_height)
                    .vertical_bounds(pane, path, LIST_HEADER_HEIGHT)?;
            Some(reveal_target_y(
                pane.list_viewport.as_ref(),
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
                    let row_height =
                        crate::list_view::list_row_height(self.user_config.list_view_density);
                    // 与列表渲染同流:真实条目+传输占位+展开状态行。
                    let content_height = LIST_HEADER_HEIGHT
                        + crate::transfer_placeholder_view::list_row_layout(self, pane, row_height)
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
                        let count = self.column_items(pane_id, &directory).count();
                        let content_height = geometry.content_height(count);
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
                // 别的看得见哪几项由它们自己报，这里没有记着的位置。
                BrowserViewMode::Icons
                | BrowserViewMode::Gallery
                | BrowserViewMode::Compact
                | BrowserViewMode::Tiles
                | BrowserViewMode::Content => {}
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

    pub(super) fn toggle_list_directory(
        &mut self,
        pane_id: BrowserPaneId,
        path: PathBuf,
    ) -> Task<Message> {
        self.activate_pane(pane_id);
        self.toggle_list_directory_for_path(path)
    }

    /// 列表、图标网格就地展开、收起一个文件夹：点箭头和键盘都经过这里。
    fn toggle_list_directory_for_path(&mut self, path: PathBuf) -> Task<Message> {
        if !self.entry_acts_as_directory(&path) {
            return Task::none();
        }
        let load = if self.tab().expanded_directories.contains_key(&path) {
            self.tab_mut().close_expanded_directory(&path);
            Task::none()
        } else if self.tab().location.expands_entries_in_place() {
            self.load_column(path)
        } else {
            return Task::none();
        };
        Task::batch([
            load,
            self.schedule_thumbnail_refresh(),
            self.request_browser_session_save(),
        ])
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

#[cfg(test)]
mod tests {
    use std::path::Path;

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
    fn a_viewport_past_the_end_comes_back_to_the_content() {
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

        browser.clamp_visible_pane_viewports();

        assert_eq!(browser.pane().list_viewport.unwrap().offset_y, 0.0);
    }

    /// 回归：停在栏真实底部的偏移必须原样保留，
    /// 只有越过真实底部才收回到真实底部，否则滚到底时画面来回弹。
    #[test]
    fn a_column_viewport_parked_at_the_real_bottom_stays_there() {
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
            browser.clamp_visible_pane_viewports();
            assert_eq!(browser.pane().column_viewports[&root].offset_y, expected);
        }
    }
}
