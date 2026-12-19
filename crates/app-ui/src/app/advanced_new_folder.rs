//! 高级新建文件夹弹窗的应用层：打开、更新草稿、确认入队。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::task::Task;
use iced::widget::text_editor;

use super::FileBrowser;
use crate::model::{
    AdvancedNewFolderMessage, AdvancedNewFolderState, Message, NestedParentListing,
};
use file_operations::QueuedFileOperation;

impl FileBrowser {
    pub(super) fn handle_advanced_new_folder_message(
        &mut self,
        message: AdvancedNewFolderMessage,
    ) -> Task<Message> {
        match message {
            AdvancedNewFolderMessage::Confirmed => {
                self.pending_created_entry_after = None;
                self.confirm_advanced_new_folder()
            }
            AdvancedNewFolderMessage::ConfirmedWithAfter(after) => {
                self.update_advanced_new_folder(|state| state.after_menu_open = false);
                self.pending_created_entry_after = Some(after);
                self.confirm_advanced_new_folder()
            }
            AdvancedNewFolderMessage::Cancel => {
                self.advanced_new_folder = None;
                Task::none()
            }
            AdvancedNewFolderMessage::ModeSelected(mode) => {
                self.update_advanced_new_folder(|state| state.mode = mode);
                Task::none()
            }
            AdvancedNewFolderMessage::DraftEdited(action) => {
                if let Some(state) = &mut self.advanced_new_folder {
                    self.new_folder_names_editor.perform(action);
                    state.draft = self.new_folder_names_editor.text();
                }
                Task::none()
            }
            AdvancedNewFolderMessage::DraftChanged(draft) => {
                if let Some(state) = &mut self.advanced_new_folder {
                    self.new_folder_names_editor = text_editor::Content::with_text(&draft);
                    state.draft = draft;
                }
                Task::none()
            }
            AdvancedNewFolderMessage::PrefixChanged(prefix) => {
                self.update_advanced_new_folder(|state| state.prefix = prefix);
                Task::none()
            }
            AdvancedNewFolderMessage::StartNumberChanged(start) => {
                self.update_advanced_new_folder(|state| state.start_number = start);
                Task::none()
            }
            AdvancedNewFolderMessage::CountChanged(count) => {
                self.update_advanced_new_folder(|state| state.count = count);
                Task::none()
            }
            AdvancedNewFolderMessage::GatherToggled(gather) => {
                self.update_advanced_new_folder(|state| state.gather = gather);
                Task::none()
            }
            AdvancedNewFolderMessage::AfterMenuOpenChanged(open) => {
                self.update_advanced_new_folder(|state| state.after_menu_open = open);
                Task::none()
            }
            AdvancedNewFolderMessage::SplitButtonHoverChanged(hover) => {
                self.update_advanced_new_folder(|state| state.split_button_hover = hover);
                Task::none()
            }
            AdvancedNewFolderMessage::NestedNamesProbed { prefix, listing } => {
                self.update_advanced_new_folder(|state| {
                    state.taken_deep.insert(prefix, listing);
                });
                Task::none()
            }
        }
        .chain(self.probe_missing_nested_prefixes())
    }

    /// 输入引用了但还没有快照的嵌套父目录,逐个异步探测。
    fn probe_missing_nested_prefixes(&mut self) -> Task<Message> {
        let Some(state) = &self.advanced_new_folder else {
            return Task::none();
        };
        let prefixes = state.needed_prefixes();
        if prefixes.is_empty() {
            return Task::none();
        }
        let parent = state.directory.clone();
        Task::batch(prefixes.into_iter().map(move |prefix| {
            let path = prefix
                .split('/')
                .fold(parent.clone(), |current, segment| current.join(segment));
            Task::perform(
                async move {
                    let listing = nested_parent_listing(&path).await;
                    Message::AdvancedNewFolder(AdvancedNewFolderMessage::NestedNamesProbed {
                        prefix,
                        listing,
                    })
                },
                |message| message,
            )
        }))
    }

    /// Shift+新建文件夹入口：打开弹窗。目标目录下的选中项作为
    /// 「建完移入」候选（与「用选中项新建文件夹」同一收纳语义）。
    pub(super) fn open_advanced_new_folder(&mut self, directory: PathBuf) -> Task<Message> {
        self.context_menu = None;
        // 新建要落在当前文件夹里：回收站和搜索结果都不是文件夹。
        if self.tab().current_directory().is_none() {
            return Task::none();
        }
        let taken_names = self
            .directory_listing(&directory)
            .into_iter()
            .flat_map(|entries| entries.iter())
            .filter_map(|entry| {
                entry
                    .path()
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
            })
            .collect::<HashSet<_>>();
        let gather_sources = super::selection::gather_sources_in_directory(
            &self.selected_paths_for_operation(),
            &directory,
        );
        self.advanced_new_folder = Some(AdvancedNewFolderState::new(
            directory,
            taken_names,
            gather_sources,
        ));
        // 新开的框从空的名字列表开始，和 `AdvancedNewFolderState::new` 的草稿一样。
        self.new_folder_names_editor = text_editor::Content::new();
        Task::none()
    }

    fn update_advanced_new_folder(&mut self, update: impl FnOnce(&mut AdvancedNewFolderState)) {
        if let Some(state) = &mut self.advanced_new_folder {
            update(state);
        }
    }

    fn confirm_advanced_new_folder(&mut self) -> Task<Message> {
        let Some(state) = self.advanced_new_folder.take() else {
            return Task::none();
        };
        let Some(names) = state.plan() else {
            // 有不能创建的行（非法名、父目录读不了）：弹窗留着，问题已在预览里标出。
            self.advanced_new_folder = Some(state);
            return Task::none();
        };
        let gather_sources = if state.gather {
            state.gather_sources
        } else {
            Vec::new()
        };
        self.preview_engine.clear_preview();
        self.renaming = None;
        self.cancel_file_drag_interaction();
        self.enqueue_file_operation(QueuedFileOperation::CreateDirectories {
            parent: state.directory,
            names,
            gather_sources,
        })
    }
}

/// 嵌套链父目录的现有名字。目录还不存在时为空（会由本次新建）；其它读错误如实
/// 记下，预览据此标出该行，不当作空目录（那样会漏掉重名）。
async fn nested_parent_listing(path: &Path) -> NestedParentListing {
    match directory_names(path).await {
        Ok(names) => NestedParentListing::Names(names),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            NestedParentListing::Names(HashSet::new())
        }
        Err(error) => NestedParentListing::Unreadable(error.to_string()),
    }
}

async fn directory_names(path: &Path) -> std::io::Result<HashSet<String>> {
    let mut names = HashSet::new();
    let mut entries = tokio::fs::read_dir(path).await?;
    while let Some(entry) = entries.next_entry().await? {
        // 非 UTF-8 名字不可能与输入框里的名字相同。
        if let Some(name) = entry.file_name().to_str() {
            names.insert(name.to_owned());
        }
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config;
    use crate::model::CreatedEntryAfter;

    #[tokio::test]
    async fn a_missing_parent_is_empty_and_an_unreadable_one_is_reported() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("existing")).unwrap();
        std::fs::write(root.path().join("existing/taken"), b"").unwrap();
        std::fs::write(root.path().join("file.txt"), b"not a folder").unwrap();

        assert_eq!(
            nested_parent_listing(&root.path().join("existing")).await,
            NestedParentListing::Names(HashSet::from(["taken".to_owned()]))
        );
        assert_eq!(
            nested_parent_listing(&root.path().join("missing")).await,
            NestedParentListing::Names(HashSet::new())
        );
        assert!(matches!(
            nested_parent_listing(&root.path().join("file.txt")).await,
            NestedParentListing::Unreadable(_)
        ));
    }

    #[test]
    fn confirming_with_a_row_that_cannot_be_created_keeps_the_dialog_open() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        drop(browser.open_advanced_new_folder(PathBuf::from("/workspace")));
        browser
            .advanced_new_folder
            .as_mut()
            .expect("dialog opened")
            .draft = "ok\n..".to_owned();

        drop(browser.handle_advanced_new_folder_message(AdvancedNewFolderMessage::Confirmed));

        assert!(browser.advanced_new_folder.is_some());
        assert!(browser.operation_queue.tasks().is_empty());
    }

    /// 名字列表整段换掉（Tondo 的框交回全文）：草稿和 iced 的编辑内容一起换，两边说的是同一份。
    #[test]
    fn replacing_the_name_list_keeps_the_editor_and_the_draft_in_step() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        drop(browser.open_advanced_new_folder(PathBuf::from("/workspace")));

        drop(
            browser.handle_advanced_new_folder_message(AdvancedNewFolderMessage::DraftChanged(
                "照片\n影像".to_owned(),
            )),
        );

        let state = browser.advanced_new_folder.as_ref().expect("dialog opened");
        assert_eq!(state.draft, "照片\n影像");
        assert_eq!(browser.new_folder_names_editor.text(), state.draft);
        let planned: Vec<String> = state
            .plan_detailed()
            .into_iter()
            .map(|folder| folder.path)
            .collect();
        assert_eq!(planned, ["照片", "影像"]);
    }

    fn menu_open(browser: &FileBrowser) -> bool {
        browser
            .advanced_new_folder
            .as_ref()
            .is_some_and(|state| state.after_menu_open)
    }

    #[test]
    fn hovering_the_split_button_does_not_open_the_menu() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        drop(browser.open_advanced_new_folder(PathBuf::from("/workspace")));

        drop(browser.handle_advanced_new_folder_message(
            AdvancedNewFolderMessage::SplitButtonHoverChanged(true),
        ));
        assert!(!menu_open(&browser));

        drop(browser.handle_advanced_new_folder_message(
            AdvancedNewFolderMessage::AfterMenuOpenChanged(true),
        ));
        assert!(menu_open(&browser));
        // 离开按钮不再定时收起，菜单留到点外面、选完或 Esc。
        drop(browser.handle_advanced_new_folder_message(
            AdvancedNewFolderMessage::SplitButtonHoverChanged(false),
        ));
        assert!(menu_open(&browser));
    }

    #[test]
    fn escape_closes_the_open_menu_before_the_dialog() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        drop(browser.open_advanced_new_folder(PathBuf::from("/workspace")));
        drop(browser.handle_advanced_new_folder_message(
            AdvancedNewFolderMessage::AfterMenuOpenChanged(true),
        ));

        drop(browser.dismiss_floating());
        assert!(browser.advanced_new_folder.is_some());
        assert!(!menu_open(&browser));

        drop(browser.dismiss_floating());
        assert!(browser.advanced_new_folder.is_none());
    }

    #[test]
    fn choosing_an_after_action_closes_the_menu_even_if_the_dialog_stays() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        drop(browser.open_advanced_new_folder(PathBuf::from("/workspace")));
        browser
            .advanced_new_folder
            .as_mut()
            .expect("dialog opened")
            .draft = "ok\n..".to_owned();
        drop(browser.handle_advanced_new_folder_message(
            AdvancedNewFolderMessage::AfterMenuOpenChanged(true),
        ));

        drop(browser.handle_advanced_new_folder_message(
            AdvancedNewFolderMessage::ConfirmedWithAfter(CreatedEntryAfter::Enter),
        ));

        assert!(browser.advanced_new_folder.is_some());
        assert!(!menu_open(&browser));
    }
}
