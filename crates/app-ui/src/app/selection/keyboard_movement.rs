use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::task::{Task, UiTask};
use file_core::type_ahead;

use super::super::{FileBrowser, PendingKeyboardColumnFocus};
use super::RangeSource;
use crate::model::{AddressOpening, BrowserViewMode, ExpandedDirectoryStatus, Message};
use crate::shortcuts::{MoveStep, SelectionMove};
use crate::ui_request::UiRequest;

impl FileBrowser {
    pub(crate) fn move_file_selection(&mut self, movement: SelectionMove) -> Task<Message> {
        if !self.file_browser_content_shortcuts_enabled() {
            return Task::none();
        }
        // 分栏里左右是换一栏：一栏是一个列表，它不知道旁边还有别的。
        if self.tab().view_mode() == BrowserViewMode::Columns {
            match movement.step {
                MoveStep::Left => return self.move_file_selection_to_parent_column(),
                MoveStep::Right => return self.move_file_selection_to_child_column(),
                MoveStep::Up
                | MoveStep::Down
                | MoveStep::PageUp
                | MoveStep::PageDown
                | MoveStep::First
                | MoveStep::Last => {}
            }
        }
        // 一行几个、一屏几行只有画着的列表知道：交给它走，和直接按方向键一样。
        Task::ui(UiRequest::MoveInFiles(movement))
    }

    /// 打字跳转：在移动键走的同一串项里（列表的可见行、图标的格子、多栏的当前栏）找名字
    /// 以所打内容开头的项，跳过去单选它。到截止时刻发一条消息清掉显示的缓冲。
    pub(in crate::app) fn jump_to_typed_name(&mut self, typed: char) -> Task<Message> {
        let now = Instant::now();
        // 名字里不会有 `/`，`~` 开头的名字也少见：一上来打这两个字是要输入路径，交给地址栏。
        if matches!(typed, '/' | '~') && !self.type_ahead.is_active(now) {
            return self.start_typing_path(typed);
        }
        let query = self.type_ahead.push(typed, now);
        let jump = self.jump_to_name_matching(|count, name, current| {
            type_ahead::find_match(count, name, current, &query)
        });
        Task::batch([jump, letter_input_deadline()])
    }

    /// 地址栏进入编辑，打的第一个字已经在里面、光标在它后面。
    fn start_typing_path(&mut self, first: char) -> Task<Message> {
        let pane_id = self.active_pane_id();
        let begin = self.begin_address_editing(pane_id);
        if self.address_editing.is_none() {
            return begin;
        }
        self.address_editing
            .as_mut()
            .expect("上面刚看过在编辑")
            .opened = AddressOpening::Typed;
        Task::batch([begin, self.update_address_draft(pane_id, first.to_string())])
    }

    /// vim 的 n / N：从当前项往后 / 往前找下一个匹配上一次跳转的词的项。
    pub(in crate::app) fn jump_to_adjacent_match(
        &mut self,
        needle: &str,
        direction: type_ahead::MatchDirection,
    ) -> Task<Message> {
        self.jump_to_name_matching(|count, name, current| {
            type_ahead::find_adjacent_match(count, name, current, needle, direction)
        })
    }

    /// 在移动键走的同一串项里（列表的可见行、图标的格子、多栏的当前栏）找名字匹配的项。名字按
    /// 下标现取，从当前项往后找，通常几步就到。
    fn jump_to_name_matching(
        &mut self,
        find: impl for<'n> FnOnce(usize, &dyn Fn(usize) -> Cow<'n, str>, Option<usize>) -> Option<usize>,
    ) -> Task<Message> {
        let source = match self.tab().view_mode() {
            BrowserViewMode::Columns => self
                .keyboard_column_directory()
                .and_then(|directory| self.directory_listing(&directory))
                .map(RangeSource::Listing),
            BrowserViewMode::List | BrowserViewMode::Icons => {
                self.item_sequence().map(RangeSource::Sequence)
            }
        };
        let target = source.and_then(|source| {
            let current = self
                .tab()
                .selected
                .as_deref()
                .and_then(|selected| source.position(selected));
            let name = |position: usize| {
                source
                    .path(position)
                    .and_then(Path::file_name)
                    .map(|name| name.to_string_lossy())
                    .unwrap_or_default()
            };
            let position = find(source.len(), &name, current)?;
            source.path(position).map(Path::to_path_buf)
        });
        match target {
            Some(target) => self.jump_keyboard_cursor_to(target),
            None => Task::none(),
        }
    }

    /// 光标直接落到某一项（不是一步步走过去），各视图的收尾和移动键一样。
    fn jump_keyboard_cursor_to(&mut self, target: PathBuf) -> Task<Message> {
        match self.tab().view_mode() {
            BrowserViewMode::Columns => {
                let scroll_task = self.select_path_from_keyboard(target.clone());
                Task::batch([scroll_task, self.open_column_for_keyboard_selection(target)])
            }
            BrowserViewMode::Icons | BrowserViewMode::List => {
                let scroll_task = self.select_path_from_keyboard(target);
                Task::batch([scroll_task, self.schedule_thumbnail_refresh()])
            }
        }
    }

    /// 多栏里键盘作用的栏：最后点过或键盘走到的那一栏，其次是选中项所在的栏。
    fn keyboard_column_directory(&self) -> Option<PathBuf> {
        self.focused_rendered_column_directory()
            .or_else(|| {
                self.tab()
                    .selected
                    .as_ref()
                    .and_then(|path| path.parent().map(Path::to_path_buf))
            })
            .or_else(|| self.tab().current_directory().map(Path::to_path_buf))
    }

    fn move_file_selection_to_parent_column(&mut self) -> Task<Message> {
        let Some(selected) = self.tab().selected.clone() else {
            return Task::none();
        };
        let Some(parent) = selected.parent().map(Path::to_path_buf) else {
            return Task::none();
        };
        if self.tab().current_directory() == Some(parent.as_path())
            || !self.entry_acts_as_directory(&parent)
        {
            return Task::none();
        }

        self.column_return_targets
            .insert(parent.clone(), selected.clone());
        self.select_path_from_keyboard(parent)
    }

    fn move_file_selection_to_child_column(&mut self) -> Task<Message> {
        let Some(selected) = self.tab().selected.clone() else {
            return Task::ui(UiRequest::MoveInFiles(SelectionMove::cursor(
                MoveStep::Down,
            )));
        };
        if !self.entry_acts_as_directory(&selected) {
            return Task::none();
        }

        let preferred_child = self.column_return_targets.get(&selected).cloned();
        let open_command = self.open_column_for_directory(selected.clone());
        if let Some(path) = self.keyboard_child_focus_target(&selected, preferred_child.as_deref())
        {
            self.pending_keyboard_column_focus = None;
            let scroll_task = self.select_path_from_keyboard(path.clone());
            return Task::batch([
                open_command,
                scroll_task,
                self.open_column_for_keyboard_selection(path),
            ]);
        }

        if self.directory_children_are_loading(&selected) {
            self.pending_keyboard_column_focus = Some(PendingKeyboardColumnFocus {
                pane_id: self.active_pane_id(),
                directory: selected,
                preferred_child,
            });
        } else {
            self.pending_keyboard_column_focus = None;
        }
        open_command
    }

    pub(crate) fn complete_pending_keyboard_column_focus(
        &mut self,
        directory: &Path,
    ) -> Task<Message> {
        let Some(pending) = self.pending_keyboard_column_focus.clone() else {
            return Task::none();
        };
        if pending.pane_id != self.active_pane_id() || pending.directory != directory {
            return Task::none();
        }

        self.pending_keyboard_column_focus = None;
        if self.tab().selected.as_deref() != Some(directory) {
            return Task::none();
        }

        let Some(path) =
            self.keyboard_child_focus_target(directory, pending.preferred_child.as_deref())
        else {
            return Task::none();
        };

        let scroll_task = self.select_path_from_keyboard(path.clone());
        Task::batch([scroll_task, self.open_column_for_keyboard_selection(path)])
    }

    fn keyboard_child_focus_target(
        &self,
        directory: &Path,
        preferred_child: Option<&Path>,
    ) -> Option<PathBuf> {
        let entries = self.directory_listing(directory)?;
        if let Some(preferred_child) =
            preferred_child.filter(|child| entries.position(child).is_some())
        {
            return Some(preferred_child.to_path_buf());
        }
        entries.first().map(|entry| entry.path().to_path_buf())
    }

    fn directory_children_are_loading(&self, directory: &Path) -> bool {
        self.tab()
            .expanded_directories
            .get(directory)
            .is_some_and(|expanded| matches!(expanded.status, ExpandedDirectoryStatus::Loading))
    }

    fn open_column_for_keyboard_selection(&mut self, path: PathBuf) -> Task<Message> {
        if self.entry_acts_as_directory(&path) {
            self.open_column_for_directory(path)
        } else {
            self.update_open_column_directory_for_entry(&path);
            Task::none()
        }
    }

    pub(crate) fn select_path_from_keyboard(&mut self, path: PathBuf) -> Task<Message> {
        if self.tab().view_mode() == BrowserViewMode::Columns {
            self.focused_column_directory = Some(self.entry_parent_directory(&path));
        }
        self.select_path(path.clone());
        self.tab_mut().selection_anchor = Some(path.clone());
        self.cancel_file_drag_interaction();
        self.pending_keyboard_column_focus = None;
        self.schedule_selected_metadata_for_all_panes()
    }
}

/// 字母层停一会儿后发一条消息，让到期的输入（打字缓冲、vim 待定键、`/` 跳转）作废。
pub(in crate::app) fn letter_input_deadline() -> Task<Message> {
    Task::perform(
        async { tokio::time::sleep(type_ahead::RESET_AFTER).await },
        |()| Message::LetterInputDeadlinePassed,
    )
}

#[cfg(test)]
#[path = "keyboard_movement_tests.rs"]
mod tests;
