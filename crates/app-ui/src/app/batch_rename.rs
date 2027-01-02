use std::path::Path;

use file_operations::QueuedFileOperation;

use super::FileBrowser;
use crate::model::{
    BatchRenameMessage, BatchRenameSources, BatchRenameState, BrowserLocation, Message,
};
use crate::task::Task;

impl FileBrowser {
    pub(super) fn handle_batch_rename_message(
        &mut self,
        message: BatchRenameMessage,
    ) -> Task<Message> {
        match message {
            BatchRenameMessage::OpenSelected => return self.open_batch_rename_selected(),
            BatchRenameMessage::Opened(Ok(state)) => self.batch_rename = Some(*state),
            BatchRenameMessage::Opened(Err(error)) => self.show_global_error(error.to_string()),
            BatchRenameMessage::Cancel => self.batch_rename = None,
            BatchRenameMessage::Planned(items) => {
                return self.enqueue_file_operation(QueuedFileOperation::BatchRename { items });
            }
            BatchRenameMessage::PreviewReady(revision, preview) => {
                if let Some(state) = &mut self.batch_rename {
                    state.accept_preview(revision, preview);
                }
            }
            BatchRenameMessage::Apply => {
                if let Some(state) = &mut self.batch_rename {
                    state.ask_to_apply();
                }
            }
            change => {
                if let Some(state) = &mut self.batch_rename {
                    state.apply_update(change);
                }
            }
        }
        self.follow_batch_rename()
    }

    pub(super) fn batch_rename_available_for_selection(&self) -> bool {
        let location = &self.tab().location;
        if *location == BrowserLocation::Trash || location.administrator_directory().is_some() {
            return false;
        }
        let traits = self.selection_traits();
        traits.count > 1 && traits.same_folder
    }

    /// 要改的那些在后台读，读好了才开框：选了几万个时不卡在这里。
    fn open_batch_rename_selected(&mut self) -> Task<Message> {
        if !self.batch_rename_available_for_selection() {
            return Task::none();
        }
        self.open_with = None;
        self.archive_creation = None;
        self.archive_extraction = None;
        self.renaming = None;
        self.cancel_address_editing();
        let targets = self.operation_targets();
        let folder = targets
            .entries()
            .next()
            .and_then(|entry| entry.path().parent())
            .map(Path::to_path_buf)
            .expect("选中的不止一个，都在同一个文件夹里");
        let listing = self.directory_listing(&folder).cloned().unwrap_or_default();
        Task::perform(
            async move {
                BatchRenameSources::read(folder, &targets, &listing)
                    .map(|sources| Box::new(BatchRenameState::new(sources)))
            },
            |opened| Message::BatchRename(BatchRenameMessage::Opened(opened)),
        )
    }

    /// 改过了就让后台重算预览；点过「应用」、预览也跟上了就关上框去改。
    fn follow_batch_rename(&mut self) -> Task<Message> {
        let Some(state) = &mut self.batch_rename else {
            return Task::none();
        };
        if let Some((revision, draft)) = state.start_preview() {
            return Task::perform(async move { draft.preview() }, move |preview| {
                Message::BatchRename(BatchRenameMessage::PreviewReady(revision, preview))
            });
        }
        if !state.ready_to_apply() {
            return Task::none();
        }
        let applied = self.batch_rename.take();
        let applied = applied.expect("刚看过，开着");
        Task::perform(async move { applied.into_plan() }, |items| {
            Message::BatchRename(BatchRenameMessage::Planned(items))
        })
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use file_core::{DirectoryEntry, EntryMetadata, FileKind};

    use super::*;
    use crate::app::task_driving_tests::drive;
    use crate::config;
    use crate::model::BatchRenameRuleKind;

    /// 看着真的文件夹 `folder`，里面的几个（内容就是原名）全选着。
    fn browser_choosing(folder: &Path, names: &[&str]) -> FileBrowser {
        let paths: Vec<PathBuf> = names.iter().map(|name| folder.join(name)).collect();
        for (path, name) in paths.iter().zip(names) {
            fs::write(path, name).unwrap();
        }
        let (mut browser, _) = FileBrowser::new(config::ui_thread_startup_config());
        browser.system_focused_window = Some(bennu_ui_types::window::Id::unique());
        let entry =
            |path| DirectoryEntry::new(path, FileKind::File, EntryMetadata::default(), false);
        browser.tab_mut().location = BrowserLocation::Directory(folder.to_path_buf());
        browser.tab_mut().entries = paths.iter().cloned().map(entry).collect();
        browser.tab_mut().selected = Some(paths[0].clone());
        browser.tab_mut().selected_paths = paths.into_iter().collect();
        browser
    }

    /// 框开着，加了一条在开头加字的规则。
    async fn browser_inserting(folder: &Path, names: &[&str]) -> (FileBrowser, u64) {
        let mut browser = browser_choosing(folder, names);
        let open = browser.begin_rename_selected();
        assert!(browser.renaming.is_none());
        drive(&mut browser, open).await;
        let add = BatchRenameMessage::AddRuleSelected(BatchRenameRuleKind::Insert);
        let add = browser.handle_batch_rename_message(add);
        drive(&mut browser, add).await;
        let rules = &browser.batch_rename.as_ref().unwrap().draft.rules;
        let rule = rules.last().unwrap().id;
        (browser, rule)
    }

    #[tokio::test]
    async fn applying_right_after_typing_renames_to_what_was_typed_last() {
        let folder = tempfile::tempdir().unwrap();
        let (mut browser, rule) = browser_inserting(folder.path(), &["a.txt", "b.txt"]).await;
        let mut typed = |text: &str| {
            let text = BatchRenameMessage::InsertTextChanged(rule, text.to_owned());
            browser.handle_batch_rename_message(text)
        };

        // 照第一个字算着预览时又打了一个字，接着就点了应用。
        let first = typed("x");
        let second = typed("xy");
        let apply = browser.handle_batch_rename_message(BatchRenameMessage::Apply);
        assert!(browser.batch_rename.is_some(), "预览没跟上时不能动手");
        for task in [first, second, apply] {
            drive(&mut browser, task).await;
        }

        assert!(browser.batch_rename.is_none());
        for name in ["a.txt", "b.txt"] {
            let renamed = folder.path().join(format!("xy{name}"));
            assert_eq!(fs::read_to_string(renamed).unwrap(), name);
        }
    }

    #[tokio::test]
    async fn changing_the_rules_after_applying_takes_the_apply_back() {
        let folder = tempfile::tempdir().unwrap();
        let (mut browser, rule) = browser_inserting(folder.path(), &["a.txt", "b.txt"]).await;
        let mut send = |message| browser.handle_batch_rename_message(message);

        let typed = send(BatchRenameMessage::InsertTextChanged(rule, "x".to_owned()));
        let apply = send(BatchRenameMessage::Apply);
        let more = send(BatchRenameMessage::InsertTextChanged(rule, "xy".to_owned()));
        for task in [typed, apply, more] {
            drive(&mut browser, task).await;
        }

        let state = browser.batch_rename.as_ref().expect("框还开着");
        assert_eq!(state.shown(0).target_name, "xya.txt");
        assert!(folder.path().join("a.txt").exists());
    }

    #[tokio::test]
    async fn a_preview_of_a_closed_dialog_does_not_reach_the_next_one() {
        let folder = tempfile::tempdir().unwrap();
        let (mut browser, rule) = browser_inserting(folder.path(), &["a.txt", "b.txt"]).await;
        let typed = BatchRenameMessage::InsertTextChanged(rule, "x".to_owned());
        let late = browser.handle_batch_rename_message(typed);
        drop(browser.handle_batch_rename_message(BatchRenameMessage::Cancel));
        assert!(browser.batch_rename.is_none());
        assert_eq!(browser.operation_queue.task_count(), 0);

        let open = browser.begin_rename_selected();
        drive(&mut browser, open).await;
        drive(&mut browser, late).await;

        let state = browser.batch_rename.as_ref().unwrap();
        assert_eq!(state.shown(0).target_name, "a.txt");
    }

    #[tokio::test]
    async fn opening_non_utf8_selection_rejects_the_entire_batch() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;

        let folder = tempfile::tempdir().unwrap();
        let mut browser = browser_choosing(folder.path(), &["a.txt"]);
        let odd = folder
            .path()
            .join(OsString::from_vec(b"entry-\x80".to_vec()));
        fs::write(&odd, b"odd").unwrap();
        let mut entries = browser.tab().entries.to_vec();
        entries.push(DirectoryEntry::new(
            odd.clone(),
            FileKind::File,
            EntryMetadata::default(),
            false,
        ));
        browser.tab_mut().entries = entries.into();
        browser.tab_mut().selected_paths.insert(odd.clone());

        let open = browser.handle_batch_rename_message(BatchRenameMessage::OpenSelected);
        drive(&mut browser, open).await;

        assert!(browser.batch_rename.is_none());
        assert_eq!(browser.operation_queue.task_count(), 0);
        assert!(browser
            .current_error()
            .is_some_and(|error| error.contains("non-UTF-8")));
        assert_eq!(fs::read(odd).unwrap(), b"odd");
    }
}
