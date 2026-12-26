#[cfg(test)]
mod column_tab_tests;
#[cfg(test)]
mod dropped_tests;
#[cfg(test)]
mod local_send_tests;
#[cfg(test)]
mod toolbar_button_tests;

use std::path::Path;

use crate::task::Task;
use desktop_linux::FileAccess;

use super::super::FileBrowser;
use super::drag::safe_file_drop_target;
use crate::model::{
    FileDropOrigin, FileDropTarget, InternalFileDragSnapshot, LandingFolder, Message,
    TabDropDestination, TabFileDropTarget,
};

impl FileBrowser {
    /// 别的程序拖来的文件放到了 `target` 上：地址在这里解析，问移动还是复制。
    pub(in crate::app) fn accept_files_from_elsewhere(
        &mut self,
        target: FileDropTarget,
        addresses: &[String],
    ) -> Task<Message> {
        match desktop_linux::parse_file_uri_list(&addresses.join("\n")) {
            Ok(paths) => self.dispatch_file_drop(FileDropOrigin::External(paths), target),
            Err(error) => {
                self.show_global_error(error.to_string());
                Task::none()
            }
        }
    }

    /// 自己窗口里拖着的放到了 `target` 上：按修饰键移动、复制、建链接，拖的是哪些、从哪来看起拖时记下的
    /// （[`super::own_drag`]）。
    pub(in crate::app) fn accept_own_drag(&mut self, target: FileDropTarget) -> Task<Message> {
        let drag = self.own_drag.take().expect("自己拖出来的，起拖时记下了");
        let snapshot = InternalFileDragSnapshot {
            sources: drag.paths.prepared().to_vec(),
            access: drag.access(),
            bookmark_source: drag.lone_folder().map(Path::to_path_buf),
        };
        self.dispatch_file_drop(FileDropOrigin::Internal(snapshot), target)
    }

    fn dispatch_file_drop(
        &mut self,
        origin: FileDropOrigin,
        target: FileDropTarget,
    ) -> Task<Message> {
        let Some(target) = self.live_file_drop_target(target) else {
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
            (
                FileDropOrigin::External(paths),
                FileDropTarget::AdministratorDirectory(directory),
            ) => self.request_file_drop_prompt(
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
                | FileDropTarget::Shelf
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
            (FileDropOrigin::External(paths), FileDropTarget::LocalSend) => {
                self.stage_local_send_paths(paths)
            }
            (FileDropOrigin::Internal(snapshot), FileDropTarget::LocalSendDevice(fingerprint)) => {
                self.send_paths_to_favorite(&fingerprint, snapshot.sources)
            }
            (FileDropOrigin::External(paths), FileDropTarget::LocalSendDevice(fingerprint)) => {
                self.send_paths_to_favorite(&fingerprint, paths)
            }
            (FileDropOrigin::Internal(snapshot), FileDropTarget::Shelf) => {
                self.put_on_shelf(snapshot.sources)
            }
            (FileDropOrigin::External(paths), FileDropTarget::Shelf) => self.put_on_shelf(paths),
            // 拖进终端只是打路径：不动文件，按住修饰键也一样。
            (FileDropOrigin::Internal(snapshot), FileDropTarget::Terminal(session)) => {
                self.type_dropped_paths_into_terminal(session, &snapshot.sources)
            }
            (FileDropOrigin::External(paths), FileDropTarget::Terminal(session)) => {
                self.type_dropped_paths_into_terminal(session, &paths)
            }
            // 拖到工具栏按钮上：当作选中这些文件再按它，不分复制还是移动。
            (FileDropOrigin::Internal(snapshot), FileDropTarget::ToolbarButton(target)) => {
                self.drop_files_on_toolbar_button(&target, snapshot.sources)
            }
            (FileDropOrigin::External(paths), FileDropTarget::ToolbarButton(target)) => {
                self.drop_files_on_toolbar_button(&target, paths)
            }
            (FileDropOrigin::Internal(snapshot), FileDropTarget::SidebarBookmarkSlot(slot)) => {
                snapshot.bookmark_source.map_or_else(Task::none, |source| {
                    self.insert_sidebar_bookmark(slot, source)
                })
            }
            (FileDropOrigin::External(paths), FileDropTarget::Directory(directory)) => {
                self.request_file_drop_prompt(LandingFolder::own(directory), paths)
            }
            (FileDropOrigin::External(paths), FileDropTarget::Trash) => {
                self.trash_explicit_paths(paths)
            }
            (FileDropOrigin::External(_), FileDropTarget::SidebarBookmarkSlot(_))
            | (_, FileDropTarget::Tab(_)) => Task::none(),
        }
    }

    /// 落点还在的话是哪儿：标签换成它看着的地方，标签关了、换了地方就没有。
    pub(in crate::app) fn live_file_drop_target(
        &self,
        target: FileDropTarget,
    ) -> Option<FileDropTarget> {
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
        tab.is_some_and(|tab| tab.file_drop_destination().as_ref() == Some(&target.destination))
    }
}
