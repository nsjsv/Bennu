mod wayland;
mod x11;

#[cfg(test)]
mod column_tab_tests;
#[cfg(test)]
mod dropped_tests;
#[cfg(test)]
mod local_send_tests;
#[cfg(test)]
mod toolbar_button_tests;

use std::path::PathBuf;
use std::time::Duration;

use desktop_linux::{DroppedPayload, FileAccess, FileClipboardOperation};
use iced::Point;
use crate::task::Task;

use super::super::FileBrowser;
use super::drag::{resolve_file_drag_target, safe_file_drop_target};
use super::file_drop_target::{freeze_file_drop_hit_test_bounds, resolve_file_drop_target};
use crate::breadcrumb_drop_target_bounds::breadcrumb_drop_target_bounds_command;
use crate::file_drag_hit_test_bounds::{
    file_drag_hit_test_bounds_command, FileDragHitTestBoundsRequest,
};
use crate::model::{
    BreadcrumbDropTargetBounds, FileDragHitTestBounds, FileDragSpringSource, FileDragState,
    FileDropLayoutRequest, FileDropLayoutState, FileDropOrigin, FileDropSessionIdentity,
    FileDropSessionPhase, FileDropSessionState, FileDropTarget, FrozenFileDropTarget,
    InternalFileDragSnapshot, LandingFolder, Message, TabDropDestination, TabDropHover,
    TabFileDropTarget,
};

const TAB_FILE_DROP_HOVER_DELAY: Duration = Duration::from_millis(500);

impl FileBrowser {
    pub(super) fn begin_native_external_file_drop_session(
        &mut self,
        identity: FileDropSessionIdentity,
        position: Point,
    ) -> Task<Message> {
        self.clear_file_drop_visuals();
        let request = self.next_file_drop_layout_request(
            identity,
            self.active_pane_id(),
            self.active_tab_id(),
        );
        self.file_drop_session = Some(FileDropSessionState {
            identity,
            origin: FileDropOrigin::External,
            phase: FileDropSessionPhase::Hovering,
            layout: FileDropLayoutState::Pending(request),
            position: Some(position),
            hovered_target: None,
            tab_hover: None,
            hover_generation: 0,
            pending_payload: None,
            frozen_drop_target: None,
            scroll_refresh_in_flight: None,
        });
        file_drag_hit_test_bounds_command(FileDragHitTestBoundsRequest::FileDropLayout(request))
    }

    pub(super) fn move_native_file_drop_session(
        &mut self,
        identity: FileDropSessionIdentity,
        position: Point,
    ) -> Task<Message> {
        let Some(session) = &mut self.file_drop_session else {
            return Task::none();
        };
        if session.identity != identity || session.phase != FileDropSessionPhase::Hovering {
            return Task::none();
        }
        session.position = Some(position);
        self.cursor_position.set(Some(position));
        // 内部原生拖放没有指针移动事件,边缘自动滚改由 Moved 事件重算;
        // 外部拖入悬停不自动滚(与现状一致)。
        if matches!(session.origin, FileDropOrigin::Internal(_)) {
            self.update_file_drag_edge_scroll(position);
        }
        self.refresh_hovered_target_from_ready_layout()
    }

    pub(super) fn leave_native_file_drop_session(&mut self, identity: FileDropSessionIdentity) {
        let hovering = self.file_drop_session.as_ref().is_some_and(|session| {
            session.identity == identity && session.phase == FileDropSessionPhase::Hovering
        });
        if hovering {
            self.file_drop_session = None;
            self.clear_file_drop_visuals();
            // 光标离窗后不再有 Moved 事件,残留计划会在窗口外继续滚动。
            self.stop_file_drag_edge_scroll();
        }
    }

    pub(super) fn drop_native_file_drop_session(
        &mut self,
        identity: FileDropSessionIdentity,
        position: Option<Point>,
    ) -> Task<Message> {
        let Some(session) = &mut self.file_drop_session else {
            return Task::none();
        };
        if session.identity != identity || session.phase != FileDropSessionPhase::Hovering {
            return Task::none();
        }
        session.phase = FileDropSessionPhase::Dropped;
        session.hovered_target = None;
        session.tab_hover = None;
        if let Some(position) = position {
            session.position = Some(position);
            self.cursor_position.set(Some(position));
        } else {
            session.position = None;
            session.frozen_drop_target = Some(FrozenFileDropTarget::Rejected);
        }
        // 终态后不再有 Moved 事件,边缘滚计划必须清掉。
        self.stop_file_drag_edge_scroll();
        self.freeze_file_drop_target_from_ready_layout();
        self.clear_file_drop_visuals();
        self.consume_ready_file_drop()
    }

    /// Tondo 画的窗口：文件放到了 `target` 上，地址在这里解析。别的程序拖来的问移动还是复制；自己窗口里拖出来的
    /// 和 iced 里拖的一样，按修饰键移动、复制、建链接。拖总是从按下的那个列表开始，按下就拿了焦点、它的窗格成了
    /// 活动的（`PaneFocused`），所以文件是从现在这个标签里拖出来的。
    pub(in crate::app) fn accept_files_dropped(
        &mut self,
        target: FileDropTarget,
        uris: Vec<String>,
        origin: tondo::DragOrigin,
    ) -> Task<Message> {
        let paths = match desktop_linux::parse_file_uri_list(&uris.join("\n")) {
            Ok(paths) => paths,
            Err(error) => {
                self.show_global_error(error.to_string());
                return Task::none();
            }
        };
        let origin = match origin {
            tondo::DragOrigin::OtherApp => FileDropOrigin::External,
            tondo::DragOrigin::ThisApp => FileDropOrigin::Internal(InternalFileDragSnapshot {
                source_session_id: None,
                sources: paths.clone(),
                access: match self.tab().location.administrator_directory() {
                    Some(_) => FileAccess::Administrator,
                    None => FileAccess::Own,
                },
                bookmark_source: self.new_favorite_from_drag(&paths),
            }),
        };
        self.dispatch_file_drop(origin, Some(target), paths)
    }

    pub(super) fn accept_external_file_drop_payload(
        &mut self,
        identity: FileDropSessionIdentity,
        payload: DroppedPayload,
    ) -> Task<Message> {
        let matches = self.file_drop_session.as_ref().is_some_and(|session| {
            session.identity == identity && session.origin == FileDropOrigin::External
        });
        if !matches {
            return Task::none();
        }
        if let Some(session) = &mut self.file_drop_session {
            session.pending_payload = Some(payload);
        }
        self.consume_ready_file_drop()
    }

    pub(super) fn accept_native_file_drop_failure(
        &mut self,
        identity: FileDropSessionIdentity,
        details: String,
    ) -> Task<Message> {
        if !self.cancel_file_drop_session(identity) {
            return Task::none();
        }
        self.show_global_error(details);
        Task::none()
    }

    pub(super) fn begin_iced_file_drop_session(&mut self) -> Task<Message> {
        let Some(snapshot) = self.internal_file_drag_snapshot() else {
            return Task::none();
        };
        let Some(file_drag) = &self.file_drag else {
            return Task::none();
        };
        let identity = FileDropSessionIdentity::Iced(file_drag.gesture_id);
        let request = self.next_file_drop_layout_request(
            identity,
            self.active_pane_id(),
            self.active_tab_id(),
        );
        self.file_drop_session = Some(FileDropSessionState {
            identity,
            origin: FileDropOrigin::Internal(snapshot),
            phase: FileDropSessionPhase::Hovering,
            layout: FileDropLayoutState::Pending(request),
            position: self.cursor_position.get(),
            hovered_target: None,
            tab_hover: None,
            hover_generation: 0,
            pending_payload: None,
            frozen_drop_target: None,
            scroll_refresh_in_flight: None,
        });
        file_drag_hit_test_bounds_command(FileDragHitTestBoundsRequest::FileDropLayout(request))
    }

    pub(super) fn finish_iced_file_drop(
        &mut self,
        file_drag: FileDragState,
        release_directory: Option<PathBuf>,
    ) -> Task<Message> {
        let identity = FileDropSessionIdentity::Iced(file_drag.gesture_id);
        let session_target = self
            .file_drop_session
            .as_ref()
            .filter(|session| session.identity == identity)
            .and_then(|session| session.hovered_target.clone());
        let fallback = self.file_drag_drop_directory_at_cursor();
        self.file_drop_session = None;
        self.clear_internal_file_drop_visuals();
        let sources = self.drag_source_paths(&file_drag.sources);
        let target =
            resolve_file_drag_target(&sources, release_directory, session_target, fallback);
        self.dispatch_file_drop(
            FileDropOrigin::Internal(InternalFileDragSnapshot {
                source_session_id: None,
                sources: sources.clone(),
                access: self.file_drag_source_access(&file_drag),
                bookmark_source: file_drag.bookmark_source,
            }),
            target,
            sources,
        )
    }

    pub(in crate::app) fn accept_drop_layout(
        &mut self,
        request: FileDropLayoutRequest,
        measured: FileDragHitTestBounds,
    ) -> Task<Message> {
        let Some(session) = self.file_drop_session.as_ref() else {
            return Task::none();
        };
        // 硬失效测量(tab 切换/目录重载)按 Pending 精确匹配;滚动刷新
        // 按"同会话同 pane/tab 且代更新于当前 Ready"单调替换,过期代丢弃。
        let pending_matches =
            matches!(session.layout, FileDropLayoutState::Pending(pending) if pending == request);
        let refresh_in_flight = session.scroll_refresh_in_flight.as_ref() == Some(&request);
        let scroll_refresh_matches = matches!(
            session.layout,
            FileDropLayoutState::Ready { request: ready, .. }
            if ready.identity == request.identity
                && ready.pane_id == request.pane_id
                && ready.tab_id == request.tab_id
                && ready.generation < request.generation
        ) && refresh_in_flight;
        if !pending_matches && !scroll_refresh_matches {
            return Task::none();
        }
        if self.active_pane_id() != request.pane_id || self.active_tab_id() != request.tab_id {
            // 硬失效期间 pane/tab 已切换说明会话上下文作废,整段取消;
            // 滚动刷新是拖拽中的后台换代,上下文不变,不一致只说明过期。
            if pending_matches {
                self.cancel_file_drop_session(request.identity);
            }
            return Task::none();
        }

        let hit_test_bounds = freeze_file_drop_hit_test_bounds(self, measured);
        if let Some(session) = &mut self.file_drop_session {
            session.layout = FileDropLayoutState::Ready {
                request,
                hit_test_bounds: Box::new(hit_test_bounds),
            };
            session.scroll_refresh_in_flight = None;
        }

        match self.file_drop_session.as_ref().map(|session| session.phase) {
            Some(FileDropSessionPhase::Hovering) => self.refresh_hovered_target_from_ready_layout(),
            Some(FileDropSessionPhase::Dropped) => {
                self.freeze_file_drop_target_from_ready_layout();
                self.consume_ready_file_drop()
            }
            None => Task::none(),
        }
    }

    pub(in crate::app) fn accept_tab_file_drop_entered(
        &mut self,
        gesture_id: crate::model::FileDragGestureId,
        target: TabFileDropTarget,
    ) -> Task<Message> {
        let identity = FileDropSessionIdentity::Iced(gesture_id);
        let is_matching_iced_session = self.file_drop_session.as_ref().is_some_and(|session| {
            session.identity == identity && session.phase == FileDropSessionPhase::Hovering
        });
        if !is_matching_iced_session {
            return Task::none();
        }
        self.set_file_drop_tab_target(target)
    }

    pub(in crate::app) fn accept_tab_file_drop_exited(
        &mut self,
        gesture_id: crate::model::FileDragGestureId,
        target: TabFileDropTarget,
    ) -> Task<Message> {
        let identity = FileDropSessionIdentity::Iced(gesture_id);
        let matches = self.file_drop_session.as_ref().is_some_and(|session| {
            session.identity == identity
                && session.hovered_target.as_ref() == Some(&FileDropTarget::Tab(target))
        });
        if matches {
            self.set_file_drop_target(None);
        }
        Task::none()
    }

    pub(in crate::app) fn accept_tab_file_drop_released(
        &mut self,
        gesture_id: crate::model::FileDragGestureId,
        target: TabFileDropTarget,
    ) -> Task<Message> {
        let identity = FileDropSessionIdentity::Iced(gesture_id);
        let session_matches = self.file_drop_session.as_ref().is_some_and(|session| {
            session.identity == identity
                && session.phase == FileDropSessionPhase::Hovering
                && session.hovered_target.as_ref() == Some(&FileDropTarget::Tab(target.clone()))
        });
        let source_matches = self
            .file_drag
            .as_ref()
            .is_some_and(|file_drag| file_drag.gesture_id == gesture_id);
        if !session_matches || !source_matches {
            return Task::none();
        }
        let file_drag = self.file_drag.take().expect("matching Iced file drag");
        self.file_drop_session = None;
        self.clear_internal_file_drop_visuals();
        let sources = self.drag_source_paths(&file_drag.sources);
        self.dispatch_file_drop(
            FileDropOrigin::Internal(InternalFileDragSnapshot {
                source_session_id: None,
                sources: sources.clone(),
                access: self.file_drag_source_access(&file_drag),
                bookmark_source: file_drag.bookmark_source,
            }),
            Some(FileDropTarget::Tab(target)),
            sources,
        )
    }

    pub(in crate::app) fn accept_tab_hover_elapsed(
        &mut self,
        hover: TabDropHover,
    ) -> Task<Message> {
        if !tab_file_drop_hover_delay_elapsed(hover.started_at, std::time::Instant::now()) {
            return Task::none();
        }
        let hover_matches = self.file_drop_session.as_ref().is_some_and(|session| {
            session.identity == hover.identity
                && session.phase == FileDropSessionPhase::Hovering
                && session.tab_hover.as_ref() == Some(&hover)
                && session.hovered_target.as_ref()
                    == Some(&FileDropTarget::Tab(hover.target.clone()))
                && file_drop_layout_request(&session.layout).generation == hover.layout_generation
        });
        if !hover_matches || !self.tab_file_drop_target_is_selectable(&hover.target) {
            return Task::none();
        }
        if self.tab_file_drop_target_is_current(&hover.target) {
            if let Some(session) = &mut self.file_drop_session {
                session.tab_hover = None;
            }
            return Task::none();
        }

        let measure_layout =
            self.request_file_drop_layout_measurement(hover.target.pane_id, hover.target.tab_id);
        let select_tab = self.select_tab_for_file_drop(hover.target.pane_id, hover.target.tab_id);
        Task::batch([select_tab, measure_layout])
    }

    pub(in crate::app) fn invalidate_file_drop_for_tab_close(&mut self) {
        if let Some(identity) = self
            .file_drop_session
            .as_ref()
            .map(|session| session.identity)
        {
            self.cancel_file_drop_session(identity);
        }
    }

    pub(crate) fn set_file_drop_target(&mut self, target: Option<FileDropTarget>) -> bool {
        let Some(session) = &mut self.file_drop_session else {
            return false;
        };
        if session.phase != FileDropSessionPhase::Hovering || session.hovered_target == target {
            return false;
        }
        session.hover_generation = session.hover_generation.wrapping_add(1);
        session.hovered_target = target.clone();
        session.tab_hover = None;
        self.sidebar_bookmark_drop_slot = match target {
            Some(FileDropTarget::SidebarBookmarkSlot(slot)) => Some(slot),
            _ => None,
        };
        true
    }

    pub(in crate::app) fn remeasure_active_file_drop_layout(&mut self) -> Task<Message> {
        self.request_file_drop_layout_measurement(self.active_pane_id(), self.active_tab_id())
    }

    /// 滚动偏移变化是软失效:条目映射不变,只有屏幕坐标过期。保持
    /// Ready 快照供高亮与松手 freeze 继续使用,后台按新代测量,由
    /// `accept_drop_layout` 单调替换。仅限内部原生拖放——原生 dnd 期间
    /// iced 收不到指针移动,落点完全依赖快照;外部拖入不自动滚,iced
    /// fallback 的 position 不随指针更新(refresh 会用过期位置),均不参与。
    pub(in crate::app) fn remeasure_file_drop_layout_after_scroll(&mut self) -> Task<Message> {
        let Some(session) = self.file_drop_session.as_ref() else {
            return Task::none();
        };
        let native_internal = matches!(
            session.origin,
            FileDropOrigin::Internal(InternalFileDragSnapshot {
                source_session_id: Some(_),
                ..
            })
        );
        if !native_internal
            || session.phase != FileDropSessionPhase::Hovering
            || session.frozen_drop_target.is_some()
            || !matches!(session.layout, FileDropLayoutState::Ready { .. })
        {
            return Task::none();
        }
        let identity = session.identity.clone();
        let request = self.next_file_drop_layout_request(
            identity,
            self.active_pane_id(),
            self.active_tab_id(),
        );
        if let Some(session) = &mut self.file_drop_session {
            session.scroll_refresh_in_flight = Some(request.clone());
        }
        file_drag_hit_test_bounds_command(FileDragHitTestBoundsRequest::FileDropLayout(request))
    }

    fn request_file_drop_layout_measurement(
        &mut self,
        pane_id: crate::model::BrowserPaneId,
        tab_id: usize,
    ) -> Task<Message> {
        let Some((identity, phase)) = self.file_drop_session.as_ref().and_then(|session| {
            session
                .frozen_drop_target
                .is_none()
                .then_some((session.identity, session.phase))
        }) else {
            return Task::none();
        };
        let request = self.next_file_drop_layout_request(identity, pane_id, tab_id);
        if let Some(session) = &mut self.file_drop_session {
            session.layout = FileDropLayoutState::Pending(request);
            if phase == FileDropSessionPhase::Hovering {
                session.hover_generation = session.hover_generation.wrapping_add(1);
                session.hovered_target = None;
                session.tab_hover = None;
            }
        }
        if phase == FileDropSessionPhase::Hovering {
            self.clear_file_drop_visuals();
        }
        file_drag_hit_test_bounds_command(FileDragHitTestBoundsRequest::FileDropLayout(request))
    }

    pub(in crate::app) fn cancel_file_drag_interaction(&mut self) {
        self.file_drag = None;
        self.file_drop_session = None;
        self.stop_file_drag_edge_scroll();
        self.clear_internal_file_drop_visuals();
    }

    pub(in crate::app) fn request_breadcrumb_drop_target_bounds_measurement(
        &mut self,
    ) -> Task<Message> {
        self.breadcrumb_drop_target_measurement_generation = self
            .breadcrumb_drop_target_measurement_generation
            .wrapping_add(1);
        breadcrumb_drop_target_bounds_command(self.breadcrumb_drop_target_measurement_generation)
    }

    pub(in crate::app) fn accept_breadcrumb_drop_target_bounds(
        &mut self,
        generation: u64,
        bounds: Vec<BreadcrumbDropTargetBounds>,
    ) -> Task<Message> {
        if generation == self.breadcrumb_drop_target_measurement_generation {
            self.breadcrumb_drop_target_bounds = bounds;
        }
        Task::none()
    }

    fn next_file_drop_layout_request(
        &mut self,
        identity: FileDropSessionIdentity,
        pane_id: crate::model::BrowserPaneId,
        tab_id: usize,
    ) -> FileDropLayoutRequest {
        self.file_drop_layout_generation = self.file_drop_layout_generation.wrapping_add(1);
        FileDropLayoutRequest {
            identity,
            pane_id,
            tab_id,
            generation: self.file_drop_layout_generation,
        }
    }

    fn internal_file_drag_snapshot(&self) -> Option<InternalFileDragSnapshot> {
        let file_drag = self
            .file_drag
            .as_ref()?
            .is_dragging()
            .then_some(self.file_drag.as_ref())
            .flatten()?;
        Some(InternalFileDragSnapshot {
            source_session_id: file_drag.native_dnd.session_id(),
            sources: self.drag_source_paths(&file_drag.sources),
            access: self.file_drag_source_access(file_drag),
            bookmark_source: file_drag.bookmark_source.clone(),
        })
    }

    /// 拖着的东西从哪儿读：从以管理员身份看着的文件夹里拖出来的要经 admin 后端读。
    pub(in crate::app) fn file_drag_source_access(&self, drag: &FileDragState) -> FileAccess {
        let from_administrator = self
            .pane_by_id(drag.source_pane_id)
            .and_then(|pane| pane.tabs.iter().find(|tab| tab.id == drag.source_tab_id))
            .is_some_and(|tab| tab.location.administrator_directory().is_some());
        if from_administrator {
            FileAccess::Administrator
        } else {
            FileAccess::Own
        }
    }

    pub(in crate::app) fn refresh_hovered_target_from_ready_layout(&mut self) -> Task<Message> {
        let (target, hovered_entry, hovered_sidebar, spring_hover) = self
            .file_drop_session
            .as_ref()
            .and_then(|session| {
                let position = session.position?;
                let FileDropLayoutState::Ready {
                    hit_test_bounds, ..
                } = &session.layout
                else {
                    return None;
                };
                let target = resolve_file_drop_target(
                    hit_test_bounds,
                    position,
                    internal_bookmark_source(&session.origin),
                );
                let hovered_entry = match &target {
                    Some(FileDropTarget::Directory(directory)) => hit_test_bounds
                        .entries
                        .iter()
                        .rev()
                        .find(|entry| {
                            entry.directory == *directory && entry.bounds.contains(position)
                        })
                        .map(|entry| entry.path.clone()),
                    _ => None,
                };
                // spring 候选:面包屑段落优先(地址栏区域与条目区不重叠),
                // 其次是悬停条目本身就是目录落点(目录条目)。
                let hovered_breadcrumb = match &target {
                    Some(FileDropTarget::Directory(_)) => hit_test_bounds
                        .breadcrumbs
                        .iter()
                        .filter(|target| {
                            target.viewport_bounds.contains(position)
                                && target.item_bounds.contains(position)
                        })
                        .max_by_key(|target| target.directory.components().count())
                        .map(|target| (target.pane_id, target.directory.clone())),
                    _ => None,
                };
                let spring_directory_entry = match &target {
                    Some(FileDropTarget::Directory(directory)) => hit_test_bounds
                        .entries
                        .iter()
                        .rev()
                        .find(|entry| entry.path == *directory && entry.bounds.contains(position))
                        .map(|entry| {
                            (
                                entry.pane_id,
                                entry.path.clone(),
                                FileDragSpringSource::Entry,
                            )
                        }),
                    _ => None,
                };
                let spring_hover = hovered_breadcrumb
                    .map(|(pane_id, directory)| {
                        (pane_id, directory, FileDragSpringSource::Breadcrumb)
                    })
                    .or(spring_directory_entry);
                let hovered_sidebar = match &target {
                    Some(FileDropTarget::Directory(directory)) => hit_test_bounds
                        .sidebar_directories
                        .iter()
                        .rev()
                        .find(|entry| {
                            entry.directory == *directory && entry.bounds.contains(position)
                        })
                        .map(|entry| entry.directory.clone()),
                    _ => None,
                };
                Some((target, hovered_entry, hovered_sidebar, spring_hover))
            })
            .unwrap_or_default();
        self.hovered_entry = hovered_entry;
        self.hovered_sidebar = hovered_sidebar;
        self.note_file_drag_spring_hover(spring_hover);
        let target_changed = self.set_file_drop_target(target.clone());
        self.update_file_drop_visuals(target.as_ref());
        match target {
            Some(FileDropTarget::Tab(target)) if target_changed => {
                self.schedule_tab_file_drop_hover(target)
            }
            _ => Task::none(),
        }
    }

    fn set_file_drop_tab_target(&mut self, target: TabFileDropTarget) -> Task<Message> {
        self.hovered_entry = None;
        self.hovered_sidebar = None;
        self.note_file_drag_spring_hover(None);
        let target_changed = self.set_file_drop_target(Some(FileDropTarget::Tab(target.clone())));
        self.update_file_drop_visuals(Some(&FileDropTarget::Tab(target.clone())));
        if target_changed {
            self.schedule_tab_file_drop_hover(target)
        } else {
            Task::none()
        }
    }

    fn schedule_tab_file_drop_hover(&mut self, target: TabFileDropTarget) -> Task<Message> {
        if self.tab_file_drop_target_is_current(&target)
            || !self.tab_file_drop_target_is_selectable(&target)
        {
            return Task::none();
        }
        let Some(session) = &mut self.file_drop_session else {
            return Task::none();
        };
        let hover = TabDropHover {
            identity: session.identity,
            target,
            layout_generation: file_drop_layout_request(&session.layout).generation,
            hover_generation: session.hover_generation,
            started_at: std::time::Instant::now(),
        };
        session.tab_hover = Some(hover.clone());
        Task::perform(
            async move { tokio::time::sleep(TAB_FILE_DROP_HOVER_DELAY).await },
            move |_| Message::TabFileDropHoverElapsed(hover),
        )
    }

    fn freeze_file_drop_target_from_ready_layout(&mut self) {
        let frozen = self.file_drop_session.as_ref().and_then(|session| {
            let position = session.position?;
            let FileDropLayoutState::Ready {
                hit_test_bounds, ..
            } = &session.layout
            else {
                return None;
            };
            Some(
                match resolve_file_drop_target(
                    hit_test_bounds,
                    position,
                    internal_bookmark_source(&session.origin),
                ) {
                    Some(target) => FrozenFileDropTarget::Target(target),
                    None => FrozenFileDropTarget::Rejected,
                },
            )
        });
        if let (Some(session), Some(frozen)) = (&mut self.file_drop_session, frozen) {
            session.frozen_drop_target = Some(frozen);
        }
    }

    fn consume_ready_file_drop(&mut self) -> Task<Message> {
        let ready = self.file_drop_session.as_ref().is_some_and(|session| {
            session.phase == FileDropSessionPhase::Dropped
                && session.pending_payload.is_some()
                && session.frozen_drop_target.is_some()
        });
        if !ready {
            return Task::none();
        }
        let session = self
            .file_drop_session
            .take()
            .expect("ready file drop session");
        let internal = matches!(session.origin, FileDropOrigin::Internal(_));
        if internal {
            self.clear_internal_file_drop_visuals();
        } else {
            self.clear_file_drop_visuals();
        }
        let target = match session.frozen_drop_target {
            Some(FrozenFileDropTarget::Target(target)) => Some(target),
            Some(FrozenFileDropTarget::Rejected) | None => None,
        };
        let payload = match session.pending_payload.expect("ready file drop payload") {
            DroppedPayload::Files(selection) => selection,
            // 别的程序拖进来的图片、文字、网址：存成新文件。
            DroppedPayload::Content(content) => {
                return match session.origin {
                    FileDropOrigin::External => self.save_dropped_content(target, content),
                    FileDropOrigin::Internal(_) => Task::none(),
                };
            }
        };
        let paths = match &session.origin {
            FileDropOrigin::Internal(snapshot)
                if payload.operation == FileClipboardOperation::Move
                    && payload.paths == snapshot.sources =>
            {
                snapshot.sources.clone()
            }
            FileDropOrigin::Internal(_) => return Task::none(),
            FileDropOrigin::External => payload.paths,
        };
        self.dispatch_file_drop(session.origin, target, paths)
    }

    fn dispatch_file_drop(
        &mut self,
        origin: FileDropOrigin,
        target: Option<FileDropTarget>,
        paths: Vec<PathBuf>,
    ) -> Task<Message> {
        let Some(target) = target.and_then(|target| self.live_file_drop_target(target)) else {
            return Task::none();
        };
        match (origin, target) {
            // 有一头以管理员身份：经 GVfs 复制、移动；回收站、LocalSend、工具栏按钮按路径读，读不了。
            (
                FileDropOrigin::Internal(snapshot),
                FileDropTarget::AdministratorDirectory(directory),
            ) => self.land_dragged_files(
                snapshot,
                LandingFolder {
                    directory,
                    access: FileAccess::Administrator,
                },
            ),
            (FileDropOrigin::External, FileDropTarget::AdministratorDirectory(directory)) => self
                .request_file_drop_prompt(
                    LandingFolder {
                        directory,
                        access: FileAccess::Administrator,
                    },
                    paths,
                ),
            (FileDropOrigin::Internal(snapshot), FileDropTarget::Directory(directory))
                if snapshot.access == FileAccess::Administrator =>
            {
                self.land_dragged_files(snapshot, LandingFolder::own(directory))
            }
            (
                FileDropOrigin::Internal(InternalFileDragSnapshot {
                    access: FileAccess::Administrator,
                    ..
                }),
                FileDropTarget::Trash
                | FileDropTarget::LocalSend
                | FileDropTarget::LocalSendDevice(_)
                | FileDropTarget::ToolbarButton(_),
            ) => Task::none(),
            (FileDropOrigin::Internal(snapshot), FileDropTarget::Directory(directory)) => {
                let Some(FileDropTarget::Directory(directory)) = safe_file_drop_target(
                    &snapshot.sources,
                    Some(FileDropTarget::Directory(directory)),
                ) else {
                    return Task::none();
                };
                self.move_dragged_files(snapshot.sources, directory)
            }
            (FileDropOrigin::Internal(snapshot), FileDropTarget::Trash) => {
                self.trash_explicit_paths(snapshot.sources)
            }
            // LocalSend 不区分移动或复制：按住修饰键拖过来同样只是放进待发列表。
            (FileDropOrigin::Internal(snapshot), FileDropTarget::LocalSend) => {
                self.stage_local_send_paths(snapshot.sources)
            }
            (FileDropOrigin::External, FileDropTarget::LocalSend) => {
                self.stage_local_send_paths(paths)
            }
            (FileDropOrigin::Internal(snapshot), FileDropTarget::LocalSendDevice(fingerprint)) => {
                self.send_paths_to_favorite(&fingerprint, snapshot.sources)
            }
            (FileDropOrigin::External, FileDropTarget::LocalSendDevice(fingerprint)) => {
                self.send_paths_to_favorite(&fingerprint, paths)
            }
            // 拖进终端只是打路径：不动文件，按住修饰键也一样。
            (FileDropOrigin::Internal(snapshot), FileDropTarget::Terminal(session)) => {
                self.type_dropped_paths_into_terminal(session, &snapshot.sources)
            }
            (FileDropOrigin::External, FileDropTarget::Terminal(session)) => {
                self.type_dropped_paths_into_terminal(session, &paths)
            }
            // 拖到工具栏按钮上：当作选中这些文件再按它，不分复制还是移动。
            (FileDropOrigin::Internal(snapshot), FileDropTarget::ToolbarButton(target)) => {
                self.drop_files_on_toolbar_button(&target, snapshot.sources)
            }
            (FileDropOrigin::External, FileDropTarget::ToolbarButton(target)) => {
                self.drop_files_on_toolbar_button(&target, paths)
            }
            (FileDropOrigin::Internal(snapshot), FileDropTarget::SidebarBookmarkSlot(slot)) => {
                snapshot.bookmark_source.map_or_else(Task::none, |source| {
                    self.insert_sidebar_bookmark(slot, source)
                })
            }
            (FileDropOrigin::External, FileDropTarget::Directory(directory)) => {
                self.request_file_drop_prompt(LandingFolder::own(directory), paths)
            }
            (FileDropOrigin::External, FileDropTarget::Trash) => self.trash_explicit_paths(paths),
            (FileDropOrigin::External, FileDropTarget::SidebarBookmarkSlot(_))
            | (_, FileDropTarget::Tab(_)) => Task::none(),
        }
    }

    fn live_file_drop_target(&self, target: FileDropTarget) -> Option<FileDropTarget> {
        match target {
            FileDropTarget::Tab(tab_target) => self
                .tab_file_drop_target_is_selectable(&tab_target)
                .then_some(match tab_target.destination {
                    TabDropDestination::Directory(directory) => {
                        FileDropTarget::Directory(directory)
                    }
                    TabDropDestination::Trash => FileDropTarget::Trash,
                }),
            target => Some(target),
        }
    }

    pub(in crate::app) fn tab_file_drop_target_is_selectable(
        &self,
        target: &TabFileDropTarget,
    ) -> bool {
        let tab = self
            .pane_by_id(target.pane_id)
            .and_then(|pane| pane.tabs.iter().find(|tab| tab.id == target.tab_id));
        tab.is_some_and(|tab| {
            !self.tab_is_closing_for_file_drop(target.tab_id)
                && tab.file_drop_destination().as_ref() == Some(&target.destination)
        })
    }

    fn tab_file_drop_target_is_current(&self, target: &TabFileDropTarget) -> bool {
        target.pane_id == self.active_pane_id() && target.tab_id == self.active_tab_id()
    }

    fn update_file_drop_visuals(&mut self, target: Option<&FileDropTarget>) {
        self.sidebar_bookmark_drop_slot = match target {
            Some(FileDropTarget::SidebarBookmarkSlot(slot)) => Some(*slot),
            _ => None,
        };
    }

    fn clear_file_drop_visuals(&mut self) {
        self.hovered_entry = None;
        self.hovered_sidebar = None;
        self.sidebar_bookmark_drop_slot = None;
        // spring 候选不在这里清:布局硬失效重测(拖拽中途)也走本函数,
        // 清掉会丢 fired 防抖标记;候选生命周期由悬停态收敛(note)与
        // tick 的拖拽会话兜底检查共同维护。
    }

    fn clear_internal_file_drop_visuals(&mut self) {
        self.clear_file_drop_visuals();
        self.cursor_paste_directory = None;
    }

    fn cancel_file_drop_session(&mut self, identity: FileDropSessionIdentity) -> bool {
        let matches = self
            .file_drop_session
            .as_ref()
            .is_some_and(|session| session.identity == identity);
        if matches {
            let internal = self
                .file_drop_session
                .as_ref()
                .is_some_and(|session| matches!(&session.origin, FileDropOrigin::Internal(_)));
            self.file_drop_session = None;
            if internal {
                self.clear_internal_file_drop_visuals();
            } else {
                self.clear_file_drop_visuals();
            }
        }
        matches
    }
}

pub(super) fn tab_file_drop_hover_delay_elapsed(
    started_at: std::time::Instant,
    now: std::time::Instant,
) -> bool {
    now.saturating_duration_since(started_at) >= TAB_FILE_DROP_HOVER_DELAY
}

fn internal_bookmark_source(origin: &FileDropOrigin) -> Option<&std::path::Path> {
    match origin {
        FileDropOrigin::Internal(snapshot) => snapshot.bookmark_source.as_deref(),
        FileDropOrigin::External => None,
    }
}

fn file_drop_layout_request(layout: &FileDropLayoutState) -> FileDropLayoutRequest {
    match layout {
        FileDropLayoutState::Pending(request) | FileDropLayoutState::Ready { request, .. } => {
            *request
        }
    }
}
