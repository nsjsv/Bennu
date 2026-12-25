#[cfg(test)]
mod column_tab_tests;
#[cfg(test)]
mod dropped_tests;
#[cfg(test)]
mod local_send_tests;
#[cfg(test)]
mod toolbar_button_tests;

use std::path::PathBuf;

use crate::task::Task;
use desktop_linux::FileAccess;

use super::super::FileBrowser;
use super::drag::safe_file_drop_target;
use crate::model::{
    FileDropOrigin, FileDropTarget, InternalFileDragSnapshot, LandingFolder, Message,
    TabDropDestination, TabFileDropTarget,
};

impl FileBrowser {
    /// 文件放到了 `target` 上，地址在这里解析。别的程序拖来的问移动还是复制；自己窗口里拖出来的按修饰键移动、
    /// 复制、建链接，从哪来的看起拖时记下的（[`super::own_drag`]）。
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
            tondo::DragOrigin::ThisApp => {
                let drag = self.own_drag.take().expect("自己拖出来的，起拖时记下了");
                let access = drag.access();
                FileDropOrigin::Internal(InternalFileDragSnapshot {
                    sources: paths.clone(),
                    access,
                    bookmark_source: drag.lone_folder,
                })
            }
        };
        self.dispatch_file_drop(origin, Some(target), paths)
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
            (FileDropOrigin::External, FileDropTarget::LocalSend) => {
                self.stage_local_send_paths(paths)
            }
            (FileDropOrigin::Internal(snapshot), FileDropTarget::LocalSendDevice(fingerprint)) => {
                self.send_paths_to_favorite(&fingerprint, snapshot.sources)
            }
            (FileDropOrigin::External, FileDropTarget::LocalSendDevice(fingerprint)) => {
                self.send_paths_to_favorite(&fingerprint, paths)
            }
            (FileDropOrigin::Internal(snapshot), FileDropTarget::Shelf) => {
                self.put_on_shelf(snapshot.sources)
            }
            (FileDropOrigin::External, FileDropTarget::Shelf) => self.put_on_shelf(paths),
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
