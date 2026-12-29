//! 右键解压、检查压缩包：智能解压、解压到 <包名>/、解压到…（自己选文件夹）、检查有没有损坏。
//!
//! 都先看打不打得开、要密码就问（`archive_extraction`），再排进任务。解压落在哪由 file-core
//! 在解压真正开始时定：排队期间同一个包可能已经被解过，入队时看到的空位到那时不一定还空着；
//! 而且只放进原来没有的位置，从不解进已有的文件夹。

use file_operations::file_error_text;
use std::path::PathBuf;

use file_core::{
    ArchiveCheckRequest, ArchiveExtractionPlacement, ArchiveExtractionRequest, FileError,
};

use super::archive_extraction::ArchiveJob;
use super::FileBrowser;
use crate::model::Message;

impl FileBrowser {
    /// 解压、检查只对真实目录里的压缩包：回收站不是目录，压缩包里只读。
    fn current_location_accepts_extraction(&self) -> bool {
        self.tab().current_directory().is_some_and(|directory| {
            file_core::archive_path_identity(directory) == file_core::ArchivePathIdentity::RealFile
        })
    }

    /// 右键「智能解压到当前文件夹」。
    pub(super) fn smart_extract_selected(&mut self) -> crate::task::Task<Message> {
        self.extract_selected_archives(ArchiveExtractionPlacement::Smart)
    }

    /// 右键「解压到 <包名>/」。
    pub(super) fn extract_selected_to_archive_folder(&mut self) -> crate::task::Task<Message> {
        self.extract_selected_archives(ArchiveExtractionPlacement::ArchiveFolder)
    }

    fn extract_selected_archives(
        &mut self,
        placement: ArchiveExtractionPlacement,
    ) -> crate::task::Task<Message> {
        let jobs = self
            .selected_archives_to_work_on()
            .into_iter()
            .map(|archive| {
                ArchiveExtractionRequest::new(archive, placement).map(ArchiveJob::Extract)
            })
            .collect();
        self.start_archive_jobs(jobs)
    }

    /// 右键「解压到…」：先让用户选文件夹，选好了每个包都按智能解压的规矩放进去。
    pub(super) fn choose_folder_to_extract_into(&mut self) -> crate::task::Task<Message> {
        let archives = self.selected_archives_to_work_on();
        if archives.is_empty() {
            return crate::task::Task::none();
        }
        crate::task::Task::perform(
            crate::commands::choose_directory(tr!("Extract to")),
            move |outcome| Message::ExtractionFolderChosen(archives.clone(), outcome),
        )
    }

    pub(super) fn extract_into_chosen_folder(
        &mut self,
        archives: Vec<PathBuf>,
        outcome: Result<Option<PathBuf>, String>,
    ) -> crate::task::Task<Message> {
        let folder = match outcome {
            Ok(Some(folder)) => folder,
            Ok(None) => return crate::task::Task::none(),
            Err(error) => {
                self.show_global_error(error);
                return crate::task::Task::none();
            }
        };
        let jobs = archives
            .into_iter()
            .map(|archive| {
                ArchiveExtractionRequest::into_directory(
                    archive,
                    folder.clone(),
                    ArchiveExtractionPlacement::Smart,
                )
                .map(ArchiveJob::Extract)
            })
            .collect();
        self.start_archive_jobs(jobs)
    }

    /// 右键「检查归档」：每个选中的压缩包完整读一遍，看有没有损坏。
    pub(super) fn check_selected_archives(&mut self) -> crate::task::Task<Message> {
        let jobs = self
            .selected_archives_to_work_on()
            .into_iter()
            .map(|archive| {
                Ok(ArchiveJob::Check(ArchiveCheckRequest {
                    archive,
                    password: None,
                }))
            })
            .collect();
        self.start_archive_jobs(jobs)
    }

    /// 中键点击压缩包条目的解压入口：与右键智能解压同一套入口契约
    /// （先清右键菜单、同一守卫），只是来源是单条目而不是选中集合——不清选中集，
    /// 中键解压不改变现有选择。被点击 pane 的激活在 update 分支完成，守卫因此按点击 pane 判定。
    pub(super) fn extract_archive_from_middle_click(
        &mut self,
        archive: PathBuf,
    ) -> crate::task::Task<Message> {
        if !self.current_location_accepts_extraction() {
            return crate::task::Task::none();
        }
        // 视图入口按 kind 路由，扩展名判定在状态边界兜底：非压缩包
        // 路径没有解压语义，静默吞掉而不是带着错误请求走完后续流。
        if !file_core::is_supported_archive_path(&archive) {
            return crate::task::Task::none();
        }
        let job = ArchiveExtractionRequest::new(archive, ArchiveExtractionPlacement::Smart)
            .map(ArchiveJob::Extract);
        self.start_archive_jobs(vec![job])
    }

    /// 右键菜单上对选中压缩包的那几项共用：先收起菜单，位置不对时什么都不做。
    fn selected_archives_to_work_on(&mut self) -> Vec<PathBuf> {
        if !self.current_location_accepts_extraction() {
            return Vec::new();
        }
        self.operation_targets()
            .entries()
            .filter(|entry| {
                entry.followed_kind() != file_core::FileKind::Directory
                    && entry.archive_kind().is_some()
            })
            .map(|entry| entry.path().to_path_buf())
            .collect()
    }

    fn start_archive_jobs(
        &mut self,
        jobs: Vec<Result<ArchiveJob, FileError>>,
    ) -> crate::task::Task<Message> {
        if jobs.is_empty() {
            return crate::task::Task::none();
        }
        self.clear_state_for_archive_extraction();
        let tasks = jobs
            .into_iter()
            .map(|job| match job {
                Ok(job) => self.start_archive_job(job),
                Err(error) => {
                    self.show_global_error(file_error_text(&error));
                    crate::task::Task::none()
                }
            })
            .collect::<Vec<_>>();
        crate::task::Task::batch(tasks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::BrowserLocation;
    use crate::model::BrowserPaneId;

    fn browser() -> FileBrowser {
        FileBrowser::new(crate::config::default_user_config()).0
    }

    use super::super::archive_extraction::{ArchiveExtractionInspection, ArchiveExtractionMessage};
    use file_operations::QueuedFileOperation;

    /// 放着两个压缩包的文件夹，两个都选中。
    fn browser_with_two_archives() -> (FileBrowser, tempfile::TempDir, [PathBuf; 2]) {
        let mut browser = browser();
        let directory = tempfile::tempdir().expect("temp dir");
        browser.tab_mut().location = BrowserLocation::Directory(directory.path().to_path_buf());
        let archives = ["a.zip", "b.zip"].map(|name| directory.path().join(name));
        browser.tab_mut().selected_paths = archives.iter().cloned().collect();
        (browser, directory, archives)
    }

    fn inspected(browser: &mut FileBrowser, job: ArchiveJob, outcome: ArchiveExtractionInspection) {
        drop(browser.update(Message::ArchiveExtraction(
            ArchiveExtractionMessage::Inspected { job, outcome },
        )));
    }

    fn smart(archive: &PathBuf) -> ArchiveJob {
        ArchiveJob::Extract(
            ArchiveExtractionRequest::new(archive, ArchiveExtractionPlacement::Smart).unwrap(),
        )
    }

    fn queued(browser: &FileBrowser) -> Vec<QueuedFileOperation> {
        browser
            .operation_queue
            .tasks()
            .iter()
            .map(|task| QueuedFileOperation::clone(&task.operation))
            .collect()
    }

    /// 多选几个压缩包一起解：每个包检查完都要排进去，不能只剩最后一个（以前共用一个对话框状态，
    /// 后开始的把先开始的挤掉）。
    #[test]
    fn every_selected_archive_is_extracted() {
        let (mut browser, _directory, archives) = browser_with_two_archives();

        drop(browser.smart_extract_selected());
        for archive in &archives {
            inspected(
                &mut browser,
                smart(archive),
                ArchiveExtractionInspection::Ready,
            );
        }

        let mut extracted = queued(&browser)
            .into_iter()
            .filter_map(|operation| match operation {
                QueuedFileOperation::ExtractArchive { request } => Some(request.archive),
                _ => None,
            })
            .collect::<Vec<_>>();
        extracted.sort();
        assert_eq!(extracted, archives.to_vec());
        assert!(browser.archive_extraction.is_none());
    }

    /// 两个都要密码：一次问一个，问完（或取消）一个接着问下一个；打得开的照样直接排进去。
    #[test]
    fn archives_needing_passwords_are_asked_one_at_a_time() {
        let (mut browser, _directory, [first, second]) = browser_with_two_archives();
        drop(browser.smart_extract_selected());
        inspected(
            &mut browser,
            smart(&first),
            ArchiveExtractionInspection::PasswordRequired,
        );
        inspected(
            &mut browser,
            smart(&second),
            ArchiveExtractionInspection::PasswordRequired,
        );
        assert_eq!(
            browser.archive_extraction.as_ref().unwrap().job().archive(),
            first.as_path()
        );

        drop(browser.update(Message::ArchiveExtraction(
            ArchiveExtractionMessage::PasswordChanged(
                super::super::archive_password::ArchivePasswordDraft::new("secret".to_owned()),
            ),
        )));
        drop(browser.update(Message::ArchiveExtraction(
            ArchiveExtractionMessage::Submitted,
        )));
        let with_password = browser.archive_extraction.as_ref().unwrap().job().clone();
        assert!(with_password.password().is_some());
        inspected(
            &mut browser,
            with_password,
            ArchiveExtractionInspection::Ready,
        );

        // 第一个带着密码排进去，接着问第二个。
        assert!(matches!(
            &queued(&browser)[..],
            [QueuedFileOperation::ExtractArchive { request }]
                if request.archive == first && request.password.is_some()
        ));
        assert_eq!(
            browser.archive_extraction.as_ref().unwrap().job().archive(),
            second.as_path()
        );
        // 取消第二个：没有再等着的，框关掉。
        drop(browser.update(Message::DismissFloating));
        assert!(browser.archive_extraction.is_none());
        assert_eq!(queued(&browser).len(), 1);
    }

    /// 「解压到...」：选好的文件夹就是落点，按智能解压的规矩放；取消选文件夹什么都不做。
    #[test]
    fn extracting_into_a_chosen_folder_lands_there() {
        let (mut browser, _directory, archives) = browser_with_two_archives();
        let chosen = PathBuf::from("/media/usb");

        drop(browser.update(Message::ExtractionFolderChosen(archives.to_vec(), Ok(None))));
        assert!(queued(&browser).is_empty());

        drop(browser.update(Message::ExtractionFolderChosen(
            archives.to_vec(),
            Ok(Some(chosen.clone())),
        )));
        for archive in &archives {
            let job = ArchiveJob::Extract(
                ArchiveExtractionRequest::into_directory(
                    archive,
                    chosen.clone(),
                    ArchiveExtractionPlacement::Smart,
                )
                .unwrap(),
            );
            inspected(&mut browser, job, ArchiveExtractionInspection::Ready);
        }
        assert!(queued(&browser).iter().all(|operation| matches!(
            operation,
            QueuedFileOperation::ExtractArchive { request }
                if request.landing_directory == chosen
                    && request.placement == ArchiveExtractionPlacement::Smart
        )));
        assert_eq!(queued(&browser).len(), 2);
    }

    /// 「检查归档」：打得开就排进检查任务。
    #[test]
    fn checking_queues_a_check_for_each_selected_archive() {
        let (mut browser, _directory, archives) = browser_with_two_archives();

        drop(browser.update(Message::CheckSelectedArchives));
        for archive in &archives {
            let job = ArchiveJob::Check(ArchiveCheckRequest {
                archive: archive.clone(),
                password: None,
            });
            inspected(&mut browser, job, ArchiveExtractionInspection::Ready);
        }

        let mut checked = queued(&browser)
            .into_iter()
            .filter_map(|operation| match operation {
                QueuedFileOperation::CheckArchive { request } => Some(request.archive),
                _ => None,
            })
            .collect::<Vec<_>>();
        checked.sort();
        assert_eq!(checked, archives.to_vec());
    }

    /// 外壳（安装包这类）双击交给默认程序，不当文件夹进去；真正的压缩包照旧进去。
    #[test]
    fn opening_a_container_does_not_enter_it() {
        let mut browser = browser();
        let directory = tempfile::tempdir().expect("temp dir");
        let here = BrowserLocation::Directory(directory.path().to_path_buf());
        browser.tab_mut().location = here.clone();

        drop(browser.open_path(directory.path().join("tool.deb")));
        assert_eq!(browser.tab().location, here);

        let zip = directory.path().join("photos.zip");
        drop(browser.open_path(zip.clone()));
        assert_eq!(browser.tab().location, BrowserLocation::Directory(zip));
    }

    #[test]
    fn extract_archive_from_middle_click_noops_in_trash_view() {
        let mut browser = browser();
        browser.tab_mut().location = BrowserLocation::Trash;

        drop(browser.extract_archive_from_middle_click(PathBuf::from("/workspace/bundle.zip")));

        // 与右键智能解压同规：回收站视图里中键解压不成立，无动作。
        assert!(browser.archive_extraction.is_none());
    }

    #[test]
    fn extract_archive_from_middle_click_noops_inside_archive() {
        let mut browser = browser();
        // archive_path_identity 认的是真实存在的压缩包文件：路径不存在时它就是普通路径，
        // 这里的守卫也就拦不住，所以要真的放一个文件。
        let directory = tempfile::tempdir().expect("temp dir");
        let archive = directory.path().join("bundle.zip");
        std::fs::write(&archive, b"PK\x05\x06").expect("write archive");
        browser.tab_mut().location = BrowserLocation::Directory(archive.clone());

        drop(browser.extract_archive_from_middle_click(archive));

        // 包内只读：解压目的地落在虚拟路径上没有意义，无动作。
        assert!(browser.archive_extraction.is_none());
    }

    #[test]
    fn extract_archive_from_middle_click_noops_for_non_archive_path() {
        let mut browser = browser();

        drop(browser.extract_archive_from_middle_click(PathBuf::from("/workspace/notes.txt")));

        // 视图层按 kind 路由后，状态边界仍按扩展名兜底：非压缩包
        // 路径没有解压语义，不得进入 inspect 流。
        assert!(browser.archive_extraction.is_none());
    }

    #[test]
    fn archive_middle_press_activates_clicked_pane_before_guard() {
        let mut browser = browser();
        // Ctrl+中键先造出双栏布局，激活态落在新建的 SECOND pane。
        browser.keyboard_modifiers = bennu_ui_types::keyboard::Modifiers::CTRL;
        drop(browser.update(Message::OpenDirectoryFromMiddleClick(
            BrowserPaneId::PRIMARY,
            PathBuf::from("/workspace/project"),
        )));
        assert!(matches!(
            browser.pane_layout,
            crate::model::BrowserPaneLayout::Split { .. }
        ));

        drop(browser.update(Message::ArchiveMiddlePressed(
            BrowserPaneId::PRIMARY,
            PathBuf::from("/workspace/bundle.zip"),
        )));

        // 守卫读 FileBrowser 级状态，必须先切回被点击的 PRIMARY 才判定；
        // 否则双栏下会用另一栏的回收站/包内上下文误拒或误放行。
        assert_eq!(browser.active_pane_id(), BrowserPaneId::PRIMARY);
    }
}
