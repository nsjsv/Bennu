use std::path::{Path, PathBuf};

use crate::task::{Task, UiTask};
use bennu_preview::preview_loading::{classify_preview_path, PreviewPathKind};
use file_core::{archive_opens_as_folder, FileKind};

use super::super::{
    global_error::GlobalErrorSource,
    look_first::{look_first, LookPurpose},
    main_window_preview::PreviewLoadSurface,
    FileBrowser,
};
use crate::commands::{
    image_preview_dimensions_command, load_expanded_directory_command, open_file_command,
    open_terminal_command, open_video_from_command,
};
use crate::model::{
    BrowserLocation, BrowserViewMode, ExpandedDirectory, ExpandedDirectoryStatus, ImageViewports,
    LocationKey, Message, NavigationMode, PreviewState, PreviewWindowProfile, ReadFailureReason,
};

impl FileBrowser {
    pub(crate) fn activate_selected_path(&mut self) -> Task<Message> {
        if !self.file_browser_content_shortcuts_enabled() {
            return Task::none();
        }
        let Some(path) = self.lead_path().map(Path::to_path_buf) else {
            return Task::none();
        };
        self.activate_path(path)
    }

    pub(crate) fn request_preview(&mut self) -> Task<Message> {
        // 空格 toggle 的对象是键盘选中项;悬停不作门控——纯键盘操作没有
        // hovered_entry,若沿用“悬停才开”会让键盘用户永远开不了预览。
        if self.standalone_preview_session_active()
            && self.preview_engine.preview_shown_path.as_deref() == self.lead_path()
        {
            return self.close_preview_window();
        }

        self.open_preview()
    }

    /// Space toggle 的不变量：独立预览窗口会话正在活跃显示。preview 会话
    /// 状态与右侧停靠面板共享（面板会话同样置 preview 非空），单看
    /// preview.is_some() 会把面板加载误判成“独立窗口已显示”，导致面板
    /// 开着时按 Space 打不开独立窗口；补上窗口存在性即回到原语义。
    fn standalone_preview_session_active(&self) -> bool {
        self.preview_engine.preview_window.is_some() && self.preview_engine.preview.is_some()
    }

    pub(crate) fn open_path(&mut self, path: PathBuf) -> Task<Message> {
        self.activate_path(path)
    }

    pub(crate) fn activate_path(&mut self, path: PathBuf) -> Task<Message> {
        if self.tab().location == BrowserLocation::Trash {
            if !self.tab().selected_paths.contains(&path) {
                self.select_path(path);
            } else if self.tab().selected.as_deref() != Some(path.as_path()) {
                self.focus_path(path);
            }
            return self.restore_selected();
        }
        match self.active_search().map(|search| search.session_id()) {
            Some(search) => look_first(path, LookPurpose::OpenResult(search)),
            None => self.activate_listed_path(path),
        }
    }

    pub(in crate::app) fn activate_listed_path(&mut self, path: PathBuf) -> Task<Message> {
        // 以管理员身份看着时，子文件夹也以管理员身份进；文件拷副本给别的程序。
        if self.tab().location.administrator_directory().is_some() {
            return match self.followed_entry_kind(&path) {
                Some(FileKind::Directory) => {
                    self.open_as_administrator(path, NavigationMode::RecordHistory)
                }
                Some(_) | None => self.open_administrator_file(path),
            };
        }

        // 已经知道进不去（多栏里点开过、列表里展开过）：直接问，不进去，栏不动。
        if self
            .tab()
            .expanded_directories
            .get(&path)
            .is_some_and(|expanded| {
                matches!(expanded.status, ExpandedDirectoryStatus::AccessDenied)
            })
        {
            self.ask_to_open_as_administrator(path, ReadFailureReason::PermissionDenied);
            return Task::none();
        }

        match self.followed_entry_kind(&path) {
            // 压缩包视作目录：真实目录中的归档条目 kind 是 File，但
            // 双击/Enter 的动作是进入浏览；解压入口统一收在右键菜单。外壳（安装包、
            // 电子书……）照常交给默认程序，右键才进去看。
            Some(FileKind::Directory) => self.navigate_to(path, NavigationMode::RecordHistory),
            Some(_) | None if archive_opens_as_folder(&path) => {
                self.navigate_to(path, NavigationMode::RecordHistory)
            }
            // 打开的正是在预览的视频：预览先停下，播放器从停下的地方接着放（太靠头尾的从头放）。
            Some(_) | None => match self.preview_engine.hand_video_to_player(&path) {
                Some(position) => {
                    open_video_from_command(path, position, self.terminal_emulator.clone())
                }
                None => open_file_command(path, self.terminal_emulator.clone()),
            },
        }
    }

    pub(crate) fn open_terminal_here(&mut self, directory: PathBuf) -> Task<Message> {
        if self.tab().location == BrowserLocation::Trash {
            return Task::none();
        }
        open_terminal_command(directory, self.terminal_emulator.clone())
    }

    pub(crate) fn open_column_for_directory(&mut self, path: PathBuf) -> Task<Message> {
        if !self.tab().location.expands_entries_in_place() {
            return Task::none();
        }

        if !self.entry_acts_as_directory(&path) {
            return Task::none();
        }
        self.set_deepest_open_column_directory(Some(path.clone()));
        let tab = self.tab_mut();
        if !tab.expanded_directories.contains_key(&path) {
            tab.seen_places
                .forget(&LocationKey::Directory(path.clone()));
        }
        let load = self.load_column(path);
        Task::batch([load, self.request_browser_session_save()])
    }

    /// 分栏里从哪一栏展开到 `folder`：现在的第一栏，或者两者共同的上级。
    fn first_column_toward(&self, folder: &Path) -> PathBuf {
        match self.tab().current_directory() {
            Some(current) if folder.starts_with(current) => current.to_path_buf(),
            Some(current) => common_ancestor(current, folder),
            None => folder.to_path_buf(),
        }
    }

    /// 分栏里能不能一路展开到 `folder`：要换第一栏时，那个上级得也是分栏看的。
    pub(in crate::app) fn columns_reach(&self, folder: &Path) -> bool {
        let root = self.first_column_toward(folder);
        self.tab().view_mode() == BrowserViewMode::Columns
            && (self.tab().current_directory() == Some(root.as_path())
                || self.view_mode_on_arrival(&BrowserLocation::Directory(root))
                    == BrowserViewMode::Columns)
    }

    /// 多栏视图里一路展开到 `folder`（它成为最后一栏），再选中 `selection`。`folder` 在当前第一栏
    /// 下面时第一栏不动；不在时从两者共同的上级开始（第一栏换成它）。要去的地方是点名的：
    /// 不显示隐藏文件时，路上的隐藏目录和选中的隐藏条目也列在各自的上一级栏里。
    pub(in crate::app) fn reveal_in_columns(
        &mut self,
        folder: PathBuf,
        selection: Option<PathBuf>,
    ) -> Task<Message> {
        let root = self.first_column_toward(&folder);
        let named = selection.clone().unwrap_or_else(|| folder.clone());
        let mut tasks = Vec::new();
        if self.tab().current_directory() != Some(root.as_path()) {
            let mode = NavigationMode::RecordHistory;
            tasks.push(self.navigate_toward(root.clone(), mode, Some(named.clone())));
        }
        // 先换点名再开栏：要重读的上级和新开的栏都按新规则列。
        tasks.push(self.reveal_path(named));
        tasks.push(self.open_columns_down_to(&folder));
        if let Some(selection) = selection {
            self.select_path(selection);
        }
        tasks.extend([self.request_browser_session_save()]);
        Task::batch(tasks)
    }

    /// 从第一栏一路开到 `folder`（就在第一栏里、或者更深）。
    pub(in crate::app) fn open_columns_down_to(&mut self, folder: &Path) -> Task<Message> {
        let root = self.tab().current_directory();
        let mut chain = folder
            .ancestors()
            .take_while(|directory| Some(*directory) != root)
            .map(Path::to_path_buf)
            .collect::<Vec<_>>();
        chain.reverse();
        self.set_deepest_open_column_directory(chain.last().cloned());
        let columns = chain.into_iter().map(|folder| self.load_column(folder));
        Task::batch(columns.collect::<Vec<_>>())
    }

    /// 展开 `path`（就地展开、开一栏都是它）：已经开着就不动，没有就建一份“加载中”并去读。
    pub(in crate::app) fn load_column(&mut self, path: PathBuf) -> Task<Message> {
        if self.tab().expanded_directories.contains_key(&path) {
            return Task::none();
        }

        let mut expanded = ExpandedDirectory {
            entries: Default::default(),
            listing_source: None,
            status: ExpandedDirectoryStatus::Loading,
            load_generation: 0,
            load_cancel: None,
            directory_order_phase: crate::model::DirectoryOrderPhase::Ready {
                field: file_core::SortField::Name,
                direction: file_core::SortDirection::Ascending,
            },
        };
        let options = self.listing_options(self.active_pane_id(), &path);
        let (request, cancellation) = Self::next_expanded_directory_load_request(
            self.active_pane_id(),
            path.clone(),
            &mut expanded,
        );
        let tab = self.tab_mut();
        tab.expanded_directories.insert(path.clone(), expanded);
        let followed = tab.listing_to_follow(&path);
        load_expanded_directory_command(request, options, cancellation, followed)
    }

    pub(super) fn open_preview(&mut self) -> Task<Message> {
        // 包内成员按空格完全无动作:虚拟路径读不了文件,加载必然失败
        // 并弹「could not read image」全局错误;按只读浏览语义静默忽略。
        // 归档文件本身是 BrowsingRoot 但仍是真实文件,归档预览照常发起。
        if self.lead_path().is_some_and(|path| {
            file_core::archive_path_identity(path) == file_core::ArchivePathIdentity::InsideArchive
        }) {
            return Task::none();
        }
        if let Some(handed_over) = self.hand_main_window_session_over() {
            return handed_over;
        }
        // 空格驱动的加载会话面向独立窗口:异步回流时窗口尺寸/聚焦动作
        // 全部照旧;面板发起的会话经 sync_right_dock_panels 另行标注。
        self.preview_engine.preview_load_surface = PreviewLoadSurface::StandaloneWindow;
        // 内部“先关后开”会复位固定状态；切换预览内容时必须保留用户设定的固定。
        let pinned = self.preview_engine.preview_window_pinned;
        let close_window_command = self.close_preview_window();

        // 悬停在条目上但没有选中项：无操作。
        let Some(path) = self.lead_path().map(Path::to_path_buf) else {
            return Task::none();
        };
        close_window_command.chain(self.present_preview_target(path, pinned))
    }

    /// 打开预览的后半段：登记目标和钉住，再进会话诞生的边界。
    /// 空格先关窗再走这里；←/→ 换图在原来的窗口里直接走这里。
    pub(in crate::app) fn present_preview_target(
        &mut self,
        path: PathBuf,
        pinned: bool,
    ) -> Task<Message> {
        let kind = self.followed_entry_kind(&path).unwrap_or(FileKind::Other);
        self.preview_engine.preview_shown_path = Some(path.clone());
        self.preview_engine.preview_window_pinned = pinned;
        self.open_preview_for_resolved_path(path, kind)
    }

    /// 预览会话诞生的唯一边界：空格、面板、重试，以及远程下载和管理员副本的回流都从这里进。
    /// 没有内容可预览的显示文件卡片；有大小上限的先过大小关，过了再往下走。
    pub(in crate::app) fn open_preview_for_resolved_path(
        &mut self,
        path: PathBuf,
        kind: FileKind,
    ) -> Task<Message> {
        // 新预览会话不复用上一个文件的缩放/平移（两个面都是）；同会话内的
        // 缩略图→原图替换不经过这里，视口得以保留。
        self.preview_engine.image_viewports = ImageViewports::default();
        if kind != FileKind::File {
            if self.is_seen_as_administrator(&path) {
                // 文件夹预览按路径列内容，以管理员身份看着的读不了。
                return crate::task::Task::preview(
                    self.preview_engine
                        .show_file_facts(path, kind)
                        .map(Message::Preview),
                );
            }
            // 目录由 load_preview 展开成文件夹预览，Symlink/Other 是文件卡片。
            let window_command =
                self.preview_window_presentation_command(PreviewWindowProfile::Regular);
            self.preview_engine.clear_preview();
            self.preview_engine.preview = Some(PreviewState::Loading(path.clone()));
            self.retract_global_error(GlobalErrorSource::Preview);
            return Task::batch([
                window_command,
                crate::task::Task::preview(
                    self.preview_engine
                        .load_preview(
                            path,
                            kind,
                            self.user_config.preview_extension_rules.clone(),
                            self.options.clone(),
                        )
                        .map(Message::Preview),
                ),
                self.request_browser_session_save(),
            ]);
        }
        let Some(classification) =
            classify_preview_path(&path, &self.user_config.preview_extension_rules)
        else {
            return crate::task::Task::preview(
                self.preview_engine
                    .show_file_facts(path, kind)
                    .map(Message::Preview),
            );
        };
        if self.is_seen_as_administrator(&path) {
            // 只读副本拷好后从这里再进一次，大小关量的是副本。
            let window_command =
                self.preview_window_presentation_command(PreviewWindowProfile::Regular);
            return Task::batch([window_command, self.preview_administrator_file(path)]);
        }
        if classification == PreviewPathKind::Image {
            if let Some(opened) = self.open_gallery_neighbour(&path) {
                return opened;
            }
            self.show_thumbnail_while_loading(&path);
        }
        let limit = classification.size_limit(self.user_config.preview_size_limits);
        if limit == 0 {
            return self.continue_admitted_preview(path, classification);
        }
        crate::task::Task::preview(
            self.preview_engine
                .check_size_before_preview(path, classification, limit)
                .map(Message::Preview),
        )
    }

    /// 过了大小关：空格窗口里远程挂载上要整个拿到本地才能解的文件先下载（下载完从会话边界
    /// 再进一次）；面板直接读挂载路径。其余按类型起加载。
    pub(in crate::app) fn continue_admitted_preview(
        &mut self,
        path: PathBuf,
        classification: PreviewPathKind,
    ) -> Task<Message> {
        if self.preview_engine.preview_load_surface == PreviewLoadSurface::StandaloneWindow
            && classification.needs_local_copy()
            && self.path_is_remote_mount(&path)
        {
            return self.start_remote_preview_download(path);
        }
        self.start_classified_preview(path, classification)
    }

    fn start_classified_preview(
        &mut self,
        path: PathBuf,
        classification: PreviewPathKind,
    ) -> Task<Message> {
        match classification {
            PreviewPathKind::Document => self.start_document_preview(path),
            // 是不是动图由尺寸探测看内容决定（accept_image_preview_dimensions）。
            PreviewPathKind::Image => {
                self.preview_engine.show_image_loading(path.clone());
                self.retract_global_error(GlobalErrorSource::Preview);
                let generation = self.preview_engine.next_original_image_preview_generation();
                Task::batch([
                    crate::task::Task::preview(
                        self.preview_engine
                            .preview_window_deadline_command(
                                path.clone(),
                                PreviewWindowProfile::Image,
                            )
                            .map(Message::Preview),
                    ),
                    image_preview_dimensions_command(path, generation),
                    self.request_browser_session_save(),
                ])
            }
            PreviewPathKind::Video => {
                self.preview_engine.preview = Some(PreviewState::Loading(path.clone()));
                self.retract_global_error(GlobalErrorSource::Preview);
                crate::task::Task::preview(
                    bennu_preview::task::Task::batch([
                        self.preview_engine.preview_window_deadline_command(
                            path.clone(),
                            PreviewWindowProfile::Video,
                        ),
                        self.preview_engine.load_preview(
                            path,
                            FileKind::File,
                            self.user_config.preview_extension_rules.clone(),
                            self.options.clone(),
                        ),
                    ])
                    .map(Message::Preview),
                )
            }
            PreviewPathKind::Audio => {
                let window_command =
                    self.preview_window_presentation_command(PreviewWindowProfile::Audio);
                self.preview_engine.clear_preview();
                self.preview_engine.preview = Some(PreviewState::Loading(path.clone()));
                self.retract_global_error(GlobalErrorSource::Preview);
                Task::batch([
                    window_command,
                    crate::task::Task::preview(
                        self.preview_engine
                            .load_preview(
                                path,
                                FileKind::File,
                                self.user_config.preview_extension_rules.clone(),
                                self.options.clone(),
                            )
                            .map(Message::Preview),
                    ),
                    self.request_browser_session_save(),
                ])
            }
            PreviewPathKind::Archive
            | PreviewPathKind::Sqlite
            | PreviewPathKind::Font
            | PreviewPathKind::Text => {
                let window_command =
                    self.preview_window_presentation_command(PreviewWindowProfile::Regular);
                self.preview_engine.clear_preview();
                self.preview_engine.preview = Some(PreviewState::Loading(path.clone()));
                self.retract_global_error(GlobalErrorSource::Preview);
                Task::batch([
                    window_command,
                    crate::task::Task::preview(
                        self.preview_engine
                            .load_preview(
                                path,
                                FileKind::File,
                                self.user_config.preview_extension_rules.clone(),
                                self.options.clone(),
                            )
                            .map(Message::Preview),
                    ),
                    self.request_browser_session_save(),
                ])
            }
        }
    }
}

/// 两个路径最深的共同上级（绝对路径至少有 `/`）。
fn common_ancestor(left: &Path, right: &Path) -> PathBuf {
    left.ancestors()
        .find(|ancestor| right.starts_with(ancestor))
        .unwrap_or(Path::new("/"))
        .to_path_buf()
}

#[cfg(test)]
mod tests {
    use file_core::{DirectoryEntry, EntryMetadata, FileKind};

    use super::*;
    use crate::config;

    #[test]
    fn space_preview_opens_archive_root_but_not_inner_members() {
        // 回归:e2e5b29d 起 BrowsingRoot 被 `!= RealFile` 误拦,空格选中
        // 压缩包完全无反应。归档文件本身仍是真实文件,照常进预览;
        // 只有包内成员(InsideArchive)保持静默无动作。身份判定逐前缀
        // stat 真实文件系统,须用 tempdir 里的真 .zip(内容不校验)。
        let workspace = tempfile::tempdir().unwrap();
        let archive = workspace.path().join("bundle.zip");
        std::fs::write(&archive, b"stub").unwrap();

        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        browser.tab_mut().location = BrowserLocation::Directory(workspace.path().to_path_buf());
        browser.tab_mut().entries = vec![DirectoryEntry::new(
            archive.clone(),
            FileKind::File,
            EntryMetadata::default(),
            false,
        )]
        .into();
        browser.select_path(archive.clone());
        drop(browser.request_preview());

        assert!(
            matches!(browser.preview_engine.preview, Some(PreviewState::Loading(ref path)) if path == &archive),
            "归档文件本身应进入 Loading 预览会话"
        );

        // 包内成员:虚拟路径读不了文件,静默无动作,不改变预览状态。
        let (mut inner_browser, _) = FileBrowser::new(config::default_user_config());
        inner_browser.select_path(archive.join("inner.txt"));
        drop(inner_browser.request_preview());

        assert!(
            inner_browser.preview_engine.preview.is_none(),
            "包内成员按空格应保持静默无动作"
        );
    }
}
