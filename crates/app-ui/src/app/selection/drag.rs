use std::path::{Path, PathBuf};

use crate::task::Task;

use super::super::paths::{self, PasteTargetMode};
use super::super::FileBrowser;
use super::clipboard::split_archive_member_sources;
use crate::model::{
    BrowserPaneId, BrowserViewMode, FileDragDropIntent, FileDropTarget, InternalFileDragSnapshot,
    LandingFolder, Message, PendingOperation, TransferConflictMode, TransferSources,
};
use file_operations::{QueuedFileOperation, QueuedTransfer, TransferAccess};

impl FileBrowser {
    /// 拖放修饰键实时意图:Ctrl=强制复制(Finder Option 语义,优先于
    /// Alt);Alt=在落点创建指向源的符号链接——源与落点都在本地挂载才
    /// 成立,gvfs 等远程挂载上 symlink 不可靠,与右键菜单「创建符号链接」
    /// 同源 gating,不成立时回退移动;Shift 与无修饰均为移动意图(Shift
    /// 本身是移动修饰键),跨盘是否降级为复制由传输引擎决定。修饰键在
    /// 拖放落点实时读取,拖拽途中切换立即生效;胶囊文案与落地共用此判定。
    pub(crate) fn file_drag_drop_intent(
        &self,
        sources: &[PathBuf],
        target_directory: &Path,
    ) -> FileDragDropIntent {
        self.drop_intent(
            || {
                sources
                    .iter()
                    .all(|source| !self.path_is_remote_mount(source))
            },
            target_directory,
        )
    }

    /// Tondo 画的窗口里自己拖着的（现在这个标签选中的那些，见 `accept_files_dropped`）放不放得进 `directory`：
    /// 放进它们自己、它们里面、它们原来就在的那个文件夹都是白挪（`paths::move_is_no_op`）。拖着停在每一行上都问，
    /// 所以按 `directory` 往上查选中、按每份列表列的是哪个文件夹查，不逐个看选中的。
    pub(crate) fn own_drag_fits_into(&self, directory: &Path) -> bool {
        let selected = &self.tab().selected_paths;
        let inside = directory
            .ancestors()
            .any(|ancestor| selected.contains(ancestor));
        let holds_children = selected
            .listing_indices()
            .any(|(entries, mut indices)| match entries.directory() {
                Some(listed) => listed == directory && indices.next().is_some(),
                None => indices.any(|index| entries[index].path().parent() == Some(directory)),
            })
            || selected
                .loose_paths()
                .any(|path| path.parent() == Some(directory));
        !inside && !holds_children
    }

    /// Tondo 画的窗口：拖着文件在 `pane_id` 里的文件夹 `directory` 上停了半秒，打开它接着往里拖，和 iced 版的
    /// spring 一样：分栏里在右边开出一栏，别的走进去。
    pub(crate) fn open_rested_folder(
        &mut self,
        pane_id: BrowserPaneId,
        directory: PathBuf,
    ) -> Task<Message> {
        self.activate_pane(pane_id);
        match self.tab().view_mode() {
            BrowserViewMode::Columns => {
                self.set_deepest_open_column_directory(Some(directory.clone()));
                self.open_column_for_directory(directory)
            }
            BrowserViewMode::List | BrowserViewMode::Icons => self.activate_path(directory),
        }
    }

    fn drop_intent(
        &self,
        sources_are_local: impl FnOnce() -> bool,
        target_directory: &Path,
    ) -> FileDragDropIntent {
        let modifiers = self.keyboard_modifiers;
        if modifiers.control() && !modifiers.shift() {
            return FileDragDropIntent::Copy;
        }
        let symlinks_supported = !modifiers.shift()
            && sources_are_local()
            && !self.path_is_remote_mount(target_directory);
        if modifiers.alt() && symlinks_supported {
            return FileDragDropIntent::CreateLink;
        }
        FileDragDropIntent::Move
    }

    /// 有一头以管理员身份的拖放：按修饰键是复制还是移动（建不了链接，按移动），和粘贴同一个
    /// 落地入口。
    pub(super) fn land_dragged_files(
        &mut self,
        snapshot: InternalFileDragSnapshot,
        target: LandingFolder,
    ) -> Task<Message> {
        let intent = self.file_drag_drop_intent(&snapshot.sources, &target.directory);
        let sources = TransferSources {
            paths: snapshot.sources,
            access: snapshot.access,
        };
        let operation = match intent {
            FileDragDropIntent::Copy => PendingOperation::Copy(sources),
            FileDragDropIntent::Move | FileDragDropIntent::CreateLink => {
                PendingOperation::Move(sources)
            }
        };
        self.land_operation_in(target, operation)
            .unwrap_or_else(Task::none)
    }

    pub(super) fn move_dragged_files(
        &mut self,
        sources: Vec<PathBuf>,
        target_directory: PathBuf,
    ) -> Task<Message> {
        // 包内只读:落点目录在包内时拖拽落地语义不成立(与粘贴的包内
        // 门控同源),一处早退覆盖移动/复制/建链三种意图。
        if file_core::archive_path_identity(&target_directory)
            != file_core::ArchivePathIdentity::RealFile
        {
            return Task::none();
        }
        let intent = self.file_drag_drop_intent(&sources, &target_directory);
        // 与粘贴管线共用同一源拆分:包内成员入提取队列,真实路径走原
        // 传输管线,混合多选两路并行落地。移动与复制意图下的包内成员
        // 都降级为提取——包只读,源既删不掉也复制不出;提取管道对重名
        // 自动加 ` (2)` 后缀,不需要冲突弹窗。
        let (archive_sources, real_sources) = split_archive_member_sources(sources);
        if intent == FileDragDropIntent::CreateLink {
            // 符号链接指向包内虚拟路径只会悬空:含成员时整批不做,
            // 不产生只建了一半的链接。
            if !archive_sources.is_empty() {
                return Task::none();
            }
            return self.enqueue_dragged_symbolic_links(&real_sources, &target_directory);
        }
        let archive_members =
            (!archive_sources.is_empty()).then(|| QueuedFileOperation::ExtractArchiveMembers {
                sources: archive_sources,
                destination: target_directory.clone(),
                // 首次入队不带密码:密码错误分类后由弹窗通道补齐重试。
                password: None,
            });

        let mode = intent.conflict_mode();
        let planned_transfers = paths::transfers_into_directory(
            &target_directory,
            &real_sources,
            PasteTargetMode::Move,
        );
        let transfers = if real_sources.is_empty() {
            Task::none()
        } else if mode == TransferConflictMode::Copy {
            self.copy_dragged_files(planned_transfers, target_directory.clone())
        } else {
            // 空操作源(落点目录自身/自身子树/已在落点目录)逐个跳过而非整
            // 批拒绝:多选里混着落点目录自身时其余条目照常移动,全部空操作
            // 才无事发生。与 file_drag_directory_capsule 的显示条件同判定。
            let transfers = planned_transfers
                .into_iter()
                .filter(|transfer| !paths::move_is_no_op(&transfer.source, &target_directory))
                .collect::<Vec<_>>();
            if transfers.is_empty() {
                Task::none()
            } else {
                let open_drop_target = if real_sources
                    .first()
                    .and_then(|source| source.parent())
                    .is_some_and(|source_parent| {
                        target_directory != source_parent
                            && target_directory.starts_with(source_parent)
                    }) {
                    self.select_path(target_directory.clone());
                    self.open_column_for_directory(target_directory)
                } else {
                    Task::none()
                };
                Task::batch([
                    open_drop_target,
                    self.enqueue_or_confirm_transfers(mode, TransferAccess::OWN, transfers),
                ])
            }
        };
        // 单一出口合成:混合多选时提取与传输两路并行(与粘贴管线同构)。
        match archive_members {
            None => transfers,
            Some(members) => Task::batch([self.enqueue_file_operation(members), transfers]),
        }
    }

    /// Ctrl 拖拽的复制分支:同目录拖放视为原位副本(与「复制副本」同一套首选名
    /// 与 KeepBoth),其余目标沿用源名;把条目拖进自身子树仍然拒绝。
    fn copy_dragged_files(
        &mut self,
        planned_transfers: Vec<QueuedTransfer>,
        target_directory: PathBuf,
    ) -> Task<Message> {
        // 落点就是源本身(同目录拖放)时是原位副本;落进源的子树仍然拒绝。
        if planned_transfers.iter().any(|transfer| {
            transfer.source != transfer.target && transfer.target.starts_with(&transfer.source)
        }) {
            return Task::none();
        }
        let transfers = planned_transfers
            .into_iter()
            .map(|transfer| {
                if transfer.source != transfer.target {
                    return transfer;
                }
                let parent = transfer
                    .source
                    .parent()
                    .map_or_else(|| target_directory.clone(), Path::to_path_buf);
                self.duplicate_transfer(&transfer.source, &parent)
            })
            .collect::<Vec<_>>();
        self.enqueue_or_confirm_transfers(
            TransferConflictMode::Copy,
            TransferAccess::OWN,
            transfers,
        )
    }

    /// Alt 拖放的落地:在落点目录为每个源创建符号链接,目标一律源路径,
    /// 命名与右键菜单「创建符号链接」走同一共享唯一规则。
    fn enqueue_dragged_symbolic_links(
        &mut self,
        sources: &[PathBuf],
        target_directory: &Path,
    ) -> Task<Message> {
        let links = sources
            .iter()
            .map(|source| self.symbolic_link_creation_for(source, target_directory))
            .collect::<Vec<_>>();
        self.enqueue_file_operation(QueuedFileOperation::CreateSymbolicLinks { links })
    }
}

pub(super) fn safe_file_drop_target(
    sources: &[PathBuf],
    target: Option<FileDropTarget>,
) -> Option<FileDropTarget> {
    match target {
        Some(FileDropTarget::Directory(directory))
            if file_drag_directory_target_needs_fallback(sources, &directory) =>
        {
            None
        }
        target => target,
    }
}

fn file_drag_directory_target_needs_fallback(sources: &[PathBuf], target: &Path) -> bool {
    sources
        .iter()
        .any(|source| paths::move_is_no_op(source, target))
}
