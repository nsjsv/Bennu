use std::path::PathBuf;

use crate::task::Task;

use super::FileBrowser;
use crate::model::{
    tab_session_from_live, BrowserPane, BrowserPaneId, BrowserPaneLayout, BrowserTab,
    BrowserViewMode, FileDragPhase, Message, NavigationMode, SearchWorkspaceSessionId, SplitAxis,
    SplitRegion, TabDragMode, TabDragState, TabSplitTarget,
};

mod closed_tabs;
mod folder_middle_click_split;
mod keyboard_tabs;
pub(super) use keyboard_tabs::TabDirection;
#[cfg(test)]
mod view_mode_tests;

impl FileBrowser {
    pub(super) fn open_directory_in_new_tab(&mut self, directory: PathBuf) -> Task<Message> {
        self.add_tab_and_activate(|id, view_mode| {
            let mut tab = BrowserTab::directory(id, directory.clone());
            tab.choose_view_mode(view_mode);
            tab
        });
        Task::batch([
            self.navigate_to(directory, NavigationMode::KeepHistory),
            self.request_browser_session_save(),
        ])
    }

    pub(super) fn open_trash_in_new_tab(&mut self) -> Task<Message> {
        self.add_tab_and_activate(|id, view_mode| {
            let mut tab = BrowserTab::trash(id);
            tab.choose_view_mode(view_mode);
            tab
        });
        Task::batch([
            self.open_trash_view(NavigationMode::KeepHistory),
            self.request_browser_session_save(),
        ])
    }

    /// 在活动窗格末尾新增标签并切过去。新标签沿用当前标签的视图模式，
    /// 目录由调用方随后导航。
    fn add_tab_and_activate(&mut self, new_tab: impl FnOnce(usize, BrowserViewMode) -> BrowserTab) {
        self.cancel_address_editing();
        self.preview_engine.clear_preview();

        let tab_id = self.next_tab_id;
        self.next_tab_id += 1;
        let view_mode = self.tab().chosen_view_mode();
        let pane = self.pane_mut();
        pane.tabs.push(new_tab(tab_id, view_mode));
        pane.activate_tab(tab_id);
        self.follow_terminal_panel_directory();
    }

    pub(super) fn select_tab(&mut self, tab_id: usize) -> Task<Message> {
        if tab_id == self.pane().active_tab_id {
            return Task::none();
        }
        if !self.pane().tabs.iter().any(|tab| tab.id == tab_id) {
            return Task::none();
        }
        self.cancel_address_editing();
        self.pane_mut().activate_tab(tab_id);
        self.clear_column_interaction_context();
        self.follow_terminal_panel_directory();
        Task::batch([self.reload_current(), self.request_browser_session_save()])
    }

    /// 关掉一个标签；窗格里只剩这一个时不关。关的是正看着的，换到左边那个，左边没有就右边。
    pub(super) fn close_tab(&mut self, tab_id: usize) -> Task<Message> {
        let tabs = &self.pane().tabs;
        let Some(closing) = tabs.iter().position(|tab| tab.id == tab_id) else {
            return Task::none();
        };
        if tabs.len() == 1 {
            return Task::none();
        }
        let neighbor = tabs[if closing > 0 { closing - 1 } else { 1 }].id;
        let closed = tab_session_from_live(&tabs[closing]);
        self.remember_closed_tab(closed);
        let switched = if tab_id == self.active_tab_id() {
            self.select_tab(neighbor)
        } else {
            Task::none()
        };
        self.pane_mut().tabs.remove(closing);
        // 关掉的那个展开着的文件夹，数过的大小不再留着。
        self.prune_list_directory_summaries_to_live_roots();
        Task::batch([switched, self.request_browser_session_save()])
    }

    /// 按住 Ctrl+Shift 拖一个标签去分屏，还没松手：Tondo 的标签条这期间一直按窗口里的位置报指针。
    pub(crate) fn splitting_tab(&self) -> bool {
        self.tab_drag
            .as_ref()
            .is_some_and(|drag| drag.mode == TabDragMode::Split)
    }

    pub(super) fn start_tab_drag(&mut self, pane_id: BrowserPaneId, tab_id: usize) {
        if pane_id != self.active_pane_id() || !self.pane().tabs.iter().any(|tab| tab.id == tab_id)
        {
            return;
        }

        let mode = if self.keyboard_modifiers.control() && self.keyboard_modifiers.shift() {
            TabDragMode::Split
        } else {
            TabDragMode::Reorder
        };
        self.tab_drag = Some(TabDragState {
            source_pane_id: pane_id,
            tab_id,
            phase: FileDragPhase::WaitingForMovement {
                origin: self.cursor_or_origin(),
            },
            mode,
            split_target: None,
        });
    }

    /// Tondo 的标签条拖完松手：`pane_id` 里的标签 `moved` 放到标签 `onto` 原来的位置。按 id 认不按下标：松手时画的
    /// 那一排和现在的可能差一个刚关掉的。认不出了（刚关掉的）就不挪。
    pub(super) fn move_tab_onto(
        &mut self,
        pane_id: BrowserPaneId,
        moved: usize,
        onto: usize,
    ) -> Task<Message> {
        self.activate_pane(pane_id);
        let tabs = &self.pane().tabs;
        let from = tabs.iter().position(|tab| tab.id == moved);
        let to = tabs.iter().position(|tab| tab.id == onto);
        match (from, to) {
            (Some(from), Some(to)) if from != to => self.move_tab_within_pane(from, to),
            (Some(_), Some(_)) | (None, _) | (_, None) => Task::none(),
        }
    }

    /// 把活动窗格第 `from` 个标签页挪到第 `to` 个。拖动重排和键盘左移右移共用。
    fn move_tab_within_pane(&mut self, from: usize, to: usize) -> Task<Message> {
        let tabs = &mut self.pane_mut().tabs;
        let moved_tab = tabs.remove(from);
        tabs.insert(to, moved_tab);
        // 标签顺序属于会话模型；重排落点必须标记保存，否则重启后顺序回退。
        self.request_browser_session_save()
    }

    pub(super) fn finish_tab_drag(&mut self) -> Task<Message> {
        let Some(drag) = self.tab_drag.take() else {
            return Task::none();
        };
        if drag.mode != TabDragMode::Split || !drag.is_dragging() {
            return Task::none();
        }
        let Some(target) = drag.split_target else {
            return Task::none();
        };
        let copied_search =
            self.finish_tab_split_drag(drag.source_pane_id, drag.tab_id, target.region);
        // 分屏/跨栏移动改变了 panes 与 pane_layout；与会话保存不变量对齐。
        Task::batch([copied_search, self.request_browser_session_save()])
    }

    pub(super) fn update_tab_drag(&mut self, position: bennu_ui_types::Point) {
        let mut should_update_split_target = false;
        if let Some(drag) = &mut self.tab_drag {
            if let FileDragPhase::WaitingForMovement { origin } = drag.phase {
                let delta_x = position.x - origin.x;
                let delta_y = position.y - origin.y;
                if delta_x * delta_x + delta_y * delta_y
                    >= super::POINTER_DRAG_ACTIVATION_DISTANCE
                        * super::POINTER_DRAG_ACTIVATION_DISTANCE
                {
                    drag.phase = FileDragPhase::Dragging;
                }
            }
            should_update_split_target = drag.mode == TabDragMode::Split && drag.is_dragging();
        }

        if !should_update_split_target {
            return;
        }
        let split_target = self
            .split_region_at(position)
            .map(|region| TabSplitTarget { region });
        if let Some(drag) = &mut self.tab_drag {
            drag.split_target = split_target;
        }
    }

    fn finish_tab_split_drag(
        &mut self,
        source_pane_id: BrowserPaneId,
        tab_id: usize,
        region: SplitRegion,
    ) -> Task<Message> {
        match self.pane_layout {
            BrowserPaneLayout::Single { .. } => {
                self.split_single_pane_with_tab(source_pane_id, tab_id, region)
            }
            BrowserPaneLayout::Split {
                axis,
                first,
                second,
                first_portion,
                ..
            } => self.move_tab_to_split_side(
                source_pane_id,
                tab_id,
                region,
                axis,
                first,
                second,
                first_portion,
            ),
        }
    }

    fn split_single_pane_with_tab(
        &mut self,
        source_pane_id: BrowserPaneId,
        tab_id: usize,
        region: SplitRegion,
    ) -> Task<Message> {
        let destination_id = self.new_pane_id();
        let Some((tab, copied_search)) = self.detach_or_copy_tab(source_pane_id, tab_id) else {
            return Task::none();
        };
        self.panes.push(BrowserPane::new(destination_id, tab));

        let (first, second) = if region.places_dragged_first() {
            (destination_id, source_pane_id)
        } else {
            (source_pane_id, destination_id)
        };
        self.pane_layout = BrowserPaneLayout::Split {
            axis: region.axis(),
            first,
            second,
            active: destination_id,
            first_portion: 500,
        };
        self.reset_active_pane_context();
        self.restart_copied_search(copied_search)
    }

    fn move_tab_to_split_side(
        &mut self,
        source_pane_id: BrowserPaneId,
        tab_id: usize,
        region: SplitRegion,
        current_axis: SplitAxis,
        first: BrowserPaneId,
        second: BrowserPaneId,
        current_first_portion: u16,
    ) -> Task<Message> {
        let current_destination = if region.places_dragged_first() {
            first
        } else {
            second
        };
        let destination_id = if current_destination == source_pane_id {
            source_pane_id
        } else {
            current_destination
        };

        let mut copied_search = None;
        if destination_id == source_pane_id {
            if let Some(source) = self.pane_by_id_mut(source_pane_id) {
                if source.tabs.iter().any(|tab| tab.id == tab_id) {
                    source.activate_tab(tab_id);
                }
            }
        } else {
            let Some((tab, copied)) = self.detach_or_copy_tab(source_pane_id, tab_id) else {
                return Task::none();
            };
            copied_search = copied;
            if let Some(destination) = self.pane_by_id_mut(destination_id) {
                let tab_id = tab.id;
                destination.tabs.push(tab);
                destination.activate_tab(tab_id);
            }
        }

        let other_id = if destination_id == first {
            second
        } else {
            first
        };
        let (layout_first, layout_second) = if region.places_dragged_first() {
            (destination_id, other_id)
        } else {
            (other_id, destination_id)
        };
        self.pane_layout = BrowserPaneLayout::Split {
            axis: region.axis(),
            first: layout_first,
            second: layout_second,
            active: destination_id,
            first_portion: if current_axis == region.axis() {
                current_first_portion
            } else {
                500
            },
        };

        self.reset_active_pane_context();
        self.restart_copied_search(copied_search)
    }

    /// 拆出标签；窗格只有这一个标签时复制一份。复制出的搜索标签换了会话号，返回它，
    /// 由调用方重搜（副本不接原件的回信）。
    fn detach_or_copy_tab(
        &mut self,
        source_pane_id: BrowserPaneId,
        tab_id: usize,
    ) -> Option<(BrowserTab, Option<SearchWorkspaceSessionId>)> {
        let copied_tab = {
            let source = self.pane_by_id_mut(source_pane_id)?;
            let tab_index = source.tabs.iter().position(|tab| tab.id == tab_id)?;
            if source.tabs.len() == 1 {
                Some(source.tabs[tab_index].clone())
            } else {
                let tab = source.tabs.remove(tab_index);
                if source.active_tab_id == tab_id {
                    let adjacent_index = tab_index.min(source.tabs.len() - 1);
                    let adjacent_id = source.tabs[adjacent_index].id;
                    source.activate_tab(adjacent_id);
                }
                return Some((tab, None));
            }
        };

        let mut cloned = copied_tab?;
        cloned.id = self.next_tab_id;
        self.next_tab_id += 1;
        let copied_search = self.rebind_copied_search(&mut cloned);
        Some((cloned, copied_search))
    }
}

#[cfg(test)]
mod drag_session_save_tests {
    use super::*;
    use crate::config;

    fn save_enabled_browser(tabs: Vec<BrowserTab>) -> FileBrowser {
        let mut config = config::ui_thread_startup_config();
        config.startup_location_policy = config::StartupLocationPolicy::PreviousSession;
        config.save_view_state = config.startup_location_policy.saves_view_state();
        let (mut browser, _) = FileBrowser::new(config);
        let pane = browser.pane_mut();
        pane.active_tab_id = tabs[0].id;
        pane.tabs = tabs;
        browser
    }

    /// 换标签（点 Tondo 标签条上的一个）只是换过去，不开始拖：没有松开指针的消息来收尾。
    #[test]
    fn choosing_a_tab_switches_to_it_without_starting_a_drag() {
        let mut browser = save_enabled_browser(vec![
            BrowserTab::directory(0, PathBuf::from("/workspace/left")),
            BrowserTab::directory(1, PathBuf::from("/workspace/right")),
        ]);

        drop(browser.update(Message::TabChosen(BrowserPaneId::PRIMARY, 1)));

        assert_eq!(browser.pane().active_tab_id, 1);
        assert!(browser.tab_drag.is_none());
    }

    #[test]
    fn finishing_split_tab_drag_requests_session_save() {
        let mut browser = save_enabled_browser(vec![BrowserTab::directory(
            0,
            PathBuf::from("/workspace/left"),
        )]);
        browser.tab_drag = Some(TabDragState {
            source_pane_id: BrowserPaneId::PRIMARY,
            tab_id: 0,
            phase: FileDragPhase::Dragging,
            mode: TabDragMode::Split,
            split_target: Some(TabSplitTarget {
                region: SplitRegion::Right,
            }),
        });

        drop(browser.finish_tab_drag());

        assert!(matches!(
            browser.pane_layout,
            BrowserPaneLayout::Split { .. }
        ));
        assert!(browser.pending_browser_session_save);
    }

    #[test]
    fn finishing_tab_drag_without_split_target_does_not_request_session_save() {
        let mut browser = save_enabled_browser(vec![BrowserTab::directory(
            0,
            PathBuf::from("/workspace/left"),
        )]);
        browser.tab_drag = Some(TabDragState {
            source_pane_id: BrowserPaneId::PRIMARY,
            tab_id: 0,
            phase: FileDragPhase::Dragging,
            mode: TabDragMode::Split,
            split_target: None,
        });

        drop(browser.finish_tab_drag());

        assert!(matches!(
            browser.pane_layout,
            BrowserPaneLayout::Single { .. }
        ));
        assert!(!browser.pending_browser_session_save);
    }

    /// Tondo 的标签条拖完：按 id 挪到另一个的位置，存进会话。
    #[test]
    fn a_tab_moved_onto_another_takes_its_place() {
        let mut browser = save_enabled_browser(vec![
            BrowserTab::directory(0, PathBuf::from("/workspace/a")),
            BrowserTab::directory(1, PathBuf::from("/workspace/b")),
            BrowserTab::directory(2, PathBuf::from("/workspace/c")),
        ]);

        drop(browser.update(Message::TabMoved(BrowserPaneId::PRIMARY, 0, 2)));

        let order: Vec<usize> = browser.pane().tabs.iter().map(|tab| tab.id).collect();
        assert_eq!(order, [1, 2, 0]);
        assert!(browser.pending_browser_session_save);
    }
}
