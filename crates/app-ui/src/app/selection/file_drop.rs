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
use file_core::TagEdit;

use super::super::FileBrowser;
use super::OwnDrag;
use crate::model::{FileDropTarget, LandingFolder, Message, TabDropDestination, TabFileDropTarget};

/// 放下的文件从哪来。
pub(super) enum FileDropOrigin {
    Own(OwnDrag),
    OtherApp(Vec<PathBuf>),
}

impl FileDropOrigin {
    fn paths(self) -> Vec<PathBuf> {
        match self {
            Self::Own(drag) => drag.paths.prepared().to_vec(),
            Self::OtherApp(paths) => paths,
        }
    }
}

impl FileBrowser {
    /// 别的程序拖来的文件放到了 `target` 上：问移动还是复制。
    pub(in crate::app) fn accept_dropped_paths(
        &mut self,
        target: FileDropTarget,
        read: Result<Vec<PathBuf>, String>,
    ) -> Task<Message> {
        match read {
            Ok(paths) => self.dispatch_file_drop(FileDropOrigin::OtherApp(paths), target),
            Err(error) => {
                self.show_global_error(error);
                Task::none()
            }
        }
    }

    /// 自己窗口里拖着的放到了 `target` 上：按修饰键移动、复制、建链接，拖的是哪些、从哪来看起拖时记下的
    /// （[`super::own_drag`]）。
    pub(in crate::app) fn accept_own_drag(&mut self, target: FileDropTarget) -> Task<Message> {
        let drag = self.own_drag.take().expect("自己拖出来的，起拖时记下了");
        self.dispatch_file_drop(FileDropOrigin::Own(drag), target)
    }

    fn dispatch_file_drop(
        &mut self,
        origin: FileDropOrigin,
        target: FileDropTarget,
    ) -> Task<Message> {
        let Some(target) = self.live_file_drop_target(target) else {
            return Task::none();
        };
        match target {
            FileDropTarget::Directory(directory) => {
                self.drop_into_folder(origin, LandingFolder::own(directory))
            }
            FileDropTarget::AdministratorDirectory(directory) => self.drop_into_folder(
                origin,
                LandingFolder {
                    directory,
                    access: FileAccess::Administrator,
                },
            ),
            FileDropTarget::SidebarBookmarkSlot(slot) => match origin {
                FileDropOrigin::Own(drag) => match drag.lone_folder() {
                    Some(folder) => self.insert_sidebar_bookmark(slot, folder.to_path_buf()),
                    None => Task::none(),
                },
                FileDropOrigin::OtherApp(_) => Task::none(),
            },
            FileDropTarget::Trash => self.hand_paths_to(origin, Self::trash_explicit_paths),
            // LocalSend 不区分移动或复制：按住修饰键拖过来同样只是放进待发列表。
            FileDropTarget::LocalSend => self.hand_paths_to(origin, Self::stage_local_send_paths),
            FileDropTarget::LocalSendDevice(fingerprint) => self
                .hand_paths_to(origin, |browser, paths| {
                    browser.send_paths_to_favorite(&fingerprint, paths)
                }),
            FileDropTarget::Tag(tag) => self.hand_paths_to(origin, |browser, paths| {
                browser.edit_tags(paths.into(), vec![TagEdit::Add(tag)])
            }),
            FileDropTarget::Shelf => self.hand_paths_to(origin, Self::put_on_shelf),
            // 拖进终端只是打路径：不动文件，按住修饰键也一样。
            FileDropTarget::Terminal(session) => {
                self.type_dropped_paths_into_terminal(session, &origin.paths())
            }
            // 拖到工具栏按钮上：当作选中这些文件再按它，不分复制还是移动。
            FileDropTarget::ToolbarButton(button) => self
                .hand_paths_to(origin, |browser, paths| {
                    browser.drop_files_on_toolbar_button(&button, paths)
                }),
            FileDropTarget::Tab(_) => Task::none(),
        }
    }

    /// 自己拖的按修饰键直接落；别的程序拖来的问移动还是复制。
    fn drop_into_folder(&mut self, origin: FileDropOrigin, folder: LandingFolder) -> Task<Message> {
        match origin {
            FileDropOrigin::Own(drag) => self.land_own_drag(drag, folder),
            FileDropOrigin::OtherApp(paths) => self.request_file_drop_prompt(folder, paths),
        }
    }

    /// 按路径自己去读的地方；从以管理员身份看着的文件夹里拖来的它们读不了，不交。
    fn hand_paths_to(
        &mut self,
        origin: FileDropOrigin,
        take: impl FnOnce(&mut Self, Vec<PathBuf>) -> Task<Message>,
    ) -> Task<Message> {
        match origin {
            FileDropOrigin::Own(drag) if drag.access() == FileAccess::Administrator => Task::none(),
            origin => take(self, origin.paths()),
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
