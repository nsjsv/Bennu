//! 列表自己认手势（点、Ctrl 点、Shift 点、框选、方向键），认完把选中的结果交过来；这里照结果改状态机里的选中。

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::FileBrowser;
use crate::config::BlankDoubleClick;
use crate::context_menu_rows::{file_context_menu_rows, MenuRow};
use crate::model::{
    BrowserLocation, BrowserPaneId, DirectoryEntrySnapshot, ListColumnKind, ListSelection, Message,
};
use crate::task::Task;
use crate::transfer_placeholder_view::{list_row_layout, ListRowLayout};

impl FileBrowser {
    /// 列表、图标网格的一项一项（组头不算，展开的文件夹里的、传入中的占位都算）：和缩略图、键盘揭示用的是同一份行流。
    pub(crate) fn list_items(&self, pane_id: BrowserPaneId) -> Rc<ListRowLayout> {
        let pane = self.pane_view(pane_id).expect("画的窗格都是现在有的");
        let row_height = crate::list_view::list_row_height(self.user_config.list_view_density);
        list_row_layout(self, pane, row_height)
    }

    /// 列表、图标网格选中了哪几项，按它们认的样子给。
    pub(crate) fn list_selection(&self, pane_id: BrowserPaneId) -> ListSelection {
        let pane = self.pane_view(pane_id).expect("画的窗格都是现在有的");
        let items = self.list_items(pane_id);
        let choice = self.shown_choice(pane_id);
        let item = |path: Option<&PathBuf>| path.and_then(|path| items.item_of_path(pane, path));
        ListSelection {
            ranges: items.selected_items(pane, choice.paths).to_vec(),
            anchor: item(choice.anchor),
            cursor: item(choice.focus),
        }
    }

    /// 列表里右键菜单对着、又没选中的那几项（没开着菜单、对着选中的时是空的）。
    pub(crate) fn list_menu_target(&self, pane_id: BrowserPaneId) -> ListSelection {
        let Some(target) = self.unselected_menu_target(pane_id) else {
            return ListSelection::default();
        };
        let pane = self.pane_view(pane_id).expect("画的窗格都是现在有的");
        let items = self.list_items(pane_id);
        ListSelection {
            ranges: items.selected_items(pane, target).to_vec(),
            ..ListSelection::default()
        }
    }

    /// 在列表上按右键时的菜单。菜单开着时选中的就是菜单对着的（见 `menu_target`）；没有选中的是 `blank` 这个文件夹本身的菜单（分栏里是按在空白处的那一栏）。
    pub(crate) fn list_menu_rows(&self, blank: Option<&Path>) -> Vec<MenuRow> {
        let tab = self.tab();
        let target = tab
            .selected
            .clone()
            .or_else(|| tab.selected_paths.iter().next().map(Path::to_path_buf));
        let (menu, place) = match (&tab.location, target, blank) {
            // 回收站的菜单是另一套，接到回收站那一块时再画。
            (BrowserLocation::Trash, _, _) => return Vec::new(),
            (_, Some(target), _) => (self.entry_menu_state(target), None),
            (_, None, Some(directory)) => (
                self.blank_menu_state(directory.to_path_buf()),
                tab.display_place(directory),
            ),
            // 搜索结果、网络位置没有「这个文件夹」的菜单。
            (_, None, None) => return Vec::new(),
        };
        let mut rows = file_context_menu_rows(
            &menu,
            &self.user_config.context_menus,
            self.keyboard_modifiers,
        );
        if let Some(place) = place {
            rows.extend(self.display_menu_rows(&place));
        }
        rows
    }

    /// 项是这个窗格现在的行流里的：框架处理输入前先按最新的状态重新描述，列表看到的就是现在的行流。
    pub(super) fn choose_list_selection(
        &mut self,
        pane_id: BrowserPaneId,
        chosen: ListSelection,
    ) -> Task<Message> {
        self.activate_pane(pane_id);
        let rename = self.commit_rename_if_active();
        let pane = self
            .pane_view(pane_id)
            .expect("交回选中的窗格是照现在的状态画的");
        let items = self.list_items(pane_id);
        let path = |item: Option<usize>| item.map(|item| items.item_path(pane, item).to_path_buf());
        let (anchor, cursor) = (path(chosen.anchor), path(chosen.cursor));
        let entries = items.chosen_entries(pane, &chosen.ranges);
        self.replace_selection(entries, anchor, cursor);
        rename
    }

    /// 空白处双击：做设置里选的那件事。第一下已经清空了选中。
    pub(super) fn run_blank_double_click(&mut self, pane_id: BrowserPaneId) -> Task<Message> {
        self.activate_pane(pane_id);
        match self.user_config.blank_double_click.clone() {
            BlankDoubleClick::Run(target) => self.invoke_shortcut_target(target),
            BlankDoubleClick::Nothing => Task::none(),
        }
    }

    /// 拖着列头之间的缝：各列跟着变宽窄，先不存。
    pub(super) fn resize_list_columns(&mut self, widths: Vec<(ListColumnKind, f32)>) {
        for (kind, width) in widths {
            self.user_config
                .list_view_preferences
                .set_column_width(kind, width);
        }
    }

    /// 拖完松开：存下来。
    pub(super) fn choose_list_column_widths(
        &mut self,
        widths: Vec<(ListColumnKind, f32)>,
    ) -> Task<Message> {
        self.resize_list_columns(widths);
        self.persist_user_preferences_command()
    }

    /// 分栏里 `directory` 那一栏选中的定下来了：是一个文件夹就在右边开一栏，是文件、点在空白处就收起它右边的栏。
    pub(super) fn open_settled_column(
        &mut self,
        pane_id: BrowserPaneId,
        directory: PathBuf,
    ) -> Task<Message> {
        self.activate_pane(pane_id);
        let selected = self.tab().selected_paths.iter().next();
        let opened = match selected.map(Path::to_path_buf) {
            Some(path) => {
                self.update_open_column_directory_for_entry(&path);
                self.open_column_for_directory(path)
            }
            None => {
                self.set_deepest_open_column_directory(Some(directory));
                Task::none()
            }
        };
        Task::batch([
            opened,
            self.schedule_thumbnail_refresh(),
            self.request_browser_session_save(),
        ])
    }

    /// 分栏里 `directory` 那一栏选中的换成这几个，不开也不收右边的栏：按下时还不知道是不是要拖走它们，右键的菜单也只对着
    /// 它们。
    pub(super) fn mark_in_column(
        &mut self,
        pane_id: BrowserPaneId,
        directory: PathBuf,
        chosen: ListSelection,
    ) -> Task<Message> {
        self.activate_pane(pane_id);
        let rename = self.commit_rename_if_active();
        // 还没读到的栏一项都没有，交回来的只会是空的。
        let entries = self
            .column_listing(pane_id, &directory)
            .cloned()
            .unwrap_or_else(|| Vec::new().into());
        let chosen = self
            .column_items(pane_id, &directory)
            .choice_in_entries(chosen);
        self.focus_column_from_pointer_click(directory);
        self.replace_selection_in(&entries, chosen);
        Task::batch([
            rename,
            self.schedule_selected_metadata_for_all_panes(),
            self.request_browser_session_save(),
        ])
    }

    /// 分栏里 `directory` 那一栏列的条目：第一栏是这个标签的条目，后面的是展开了的文件夹。
    pub(crate) fn column_listing(
        &self,
        pane_id: BrowserPaneId,
        directory: &Path,
    ) -> Option<&DirectoryEntrySnapshot> {
        let tab = self.pane_tab(pane_id);
        match tab.current_directory() == Some(directory) {
            true => Some(&tab.entries),
            false => tab
                .expanded_directories
                .get(directory)
                .map(|expanded| &expanded.entries),
        }
    }

    /// 选中换成 `entries` 里的这几段。
    fn replace_selection_in(&mut self, entries: &DirectoryEntrySnapshot, chosen: ListSelection) {
        let path = |index: usize| entries[index].path().to_path_buf();
        let (anchor, cursor) = (chosen.anchor.map(path), chosen.cursor.map(path));
        self.replace_selection(vec![(entries.clone(), chosen.ranges)], anchor, cursor);
    }

    /// 选中换成这几份快照里的这几段，连选从 `anchor` 起，焦点在 `cursor`。
    fn replace_selection(
        &mut self,
        chosen: Vec<(DirectoryEntrySnapshot, Vec<Range<usize>>)>,
        anchor: Option<PathBuf>,
        cursor: Option<PathBuf>,
    ) {
        let tab = self.tab_mut();
        tab.selected_paths.replace_with(&chosen);
        tab.selection_anchor = anchor;
        match cursor {
            Some(cursor) => self.focus_path(cursor),
            None => self.tab_mut().focus_on(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::ops::Range;
    use std::path::{Path, PathBuf};

    use bennu_ui_types::keyboard::Modifiers;
    use file_core::{DirectoryEntry, EntryMetadata, FileKind};
    use futures::StreamExt;

    use crate::app::FileBrowser;
    use crate::config::default_user_config;
    use crate::context_menu_rows::MenuRow;
    use crate::context_menu_rows::MenuRowKind;
    use crate::model::{BrowserLocation, BrowserPaneId, FileAreaMenuItem, ListSelection, Message};
    use crate::shortcuts::ShortcutAction;
    use crate::task::Action;
    use crate::ui_request::UiRequest;

    /// 列表认完交回来的选中，下次描述时原样读得回来：选中的几段、连选起点、焦点都对得上。
    #[test]
    fn a_chosen_list_selection_reads_back_unchanged() {
        let (mut browser, _) = FileBrowser::new(default_user_config());
        browser.tab_mut().entries = (0..300)
            .map(|index| {
                DirectoryEntry::new(
                    PathBuf::from(format!("/workspace/item-{index:03}")),
                    FileKind::File,
                    EntryMetadata::default(),
                    false,
                )
            })
            .collect();
        let chosen = ListSelection {
            ranges: vec![200..260, 5..70, 280..281],
            anchor: Some(5),
            cursor: Some(280),
        };

        drop(browser.update(Message::ListSelectionChosen(BrowserPaneId::PRIMARY, chosen)));

        let read = browser.list_selection(BrowserPaneId::PRIMARY);
        assert_eq!(read.ranges, vec![5..70, 200..260, 280..281]);
        assert_eq!((read.anchor, read.cursor), (Some(5), Some(280)));
        assert_eq!(browser.tab().selected_paths.len(), 65 + 60 + 1);
        assert_eq!(
            browser.tab().selected.as_deref(),
            Some(std::path::Path::new("/workspace/item-280"))
        );
    }

    /// 右键菜单对着列表选中的：选中一个时改名改的是它；点在空白处（列表清空了选中）是文件夹本身的菜单。
    #[test]
    fn the_list_menu_targets_what_the_list_selected() {
        let (mut browser, _) = FileBrowser::new(default_user_config());
        browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/workspace"));
        browser.tab_mut().entries = (0..10)
            .map(|index| {
                DirectoryEntry::new(
                    PathBuf::from(format!("/workspace/item-{index}")),
                    FileKind::File,
                    EntryMetadata::default(),
                    false,
                )
            })
            .collect();
        let renames = |browser: &FileBrowser| -> Vec<PathBuf> {
            let mut rows = browser.list_menu_rows(Some(Path::new("/workspace")));
            let mut found = Vec::new();
            while let Some(row) = rows.pop() {
                rows.extend(row.members().iter().cloned());
                if let Some(Message::BeginRename(path)) = row.press_message() {
                    found.push(path.clone());
                }
            }
            found
        };
        let choose = |browser: &mut FileBrowser, ranges: Vec<Range<usize>>, cursor| {
            let chosen = ListSelection {
                ranges,
                anchor: cursor,
                cursor,
            };
            drop(browser.update(Message::ListSelectionChosen(BrowserPaneId::PRIMARY, chosen)));
        };

        choose(&mut browser, vec![7..8], Some(7));
        assert_eq!(renames(&browser), vec![PathBuf::from("/workspace/item-7")]);

        choose(&mut browser, Vec::new(), None);
        assert!(!browser
            .list_menu_rows(Some(Path::new("/workspace")))
            .is_empty());
        assert!(renames(&browser)
            .iter()
            .all(|path| !path.starts_with("/workspace/item-")));
    }

    /// 菜单里显示的键就是这一行做的事的键：按住 Alt、Shift 时行变成复制路径、永久删除，键跟着变。
    #[test]
    fn menu_rows_carry_the_shortcut_of_what_they_do() {
        let (mut browser, _) = FileBrowser::new(default_user_config());
        browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/workspace"));
        browser.select_path(PathBuf::from("/workspace/report.txt"));
        for (held, carried) in [
            (Modifiers::default(), ShortcutAction::Copy),
            (Modifiers::default(), ShortcutAction::Delete),
            (Modifiers::ALT, ShortcutAction::CopyPath),
            (Modifiers::SHIFT, ShortcutAction::DeletePermanently),
        ] {
            browser.keyboard_modifiers = held;
            assert!(
                browser
                    .list_menu_rows(None)
                    .iter()
                    .any(|row| row.shortcut == Some(carried.into())),
                "{carried:?}"
            );
        }
    }

    /// 最上面那排按钮做的就是同名那一行做的事，按住 Alt 时跟着变；眼睛藏了那一行，按钮还在。这里用不了的不出。
    #[test]
    fn the_buttons_on_top_do_what_their_rows_do() {
        let buttons = |browser: &FileBrowser, blank| -> Vec<MenuRow> {
            let rows = browser.list_menu_rows(blank);
            match rows.into_iter().next().map(|row| row.kind) {
                Some(MenuRowKind::Buttons { buttons, .. }) => buttons,
                _ => Vec::new(),
            }
        };
        let labels = |rows: &[MenuRow]| -> Vec<String> {
            rows.iter().map(|row| row.label.clone()).collect()
        };
        let (mut browser, _) = FileBrowser::new(default_user_config());
        browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/workspace"));
        let blank = Some(Path::new("/workspace"));
        assert_eq!(
            labels(&buttons(&browser, blank)),
            ["Paste", "New File", "New Folder", "Terminal"],
            "一格放不下整句，写短的"
        );

        browser.select_path(PathBuf::from("/workspace/report.txt"));
        let shown = buttons(&browser, None);
        assert_eq!(labels(&shown), ["Move", "Copy", "Paste", "Rename"]);
        let rows = browser.list_menu_rows(None);
        for button in &shown {
            let row = rows.iter().find(|row| row.label == button.label);
            let does = |row: &MenuRow| format!("{:?}", row.press_message());
            assert_eq!(does(row.expect("那一行还在")), does(button));
        }

        // 右键展开的和那一行的子菜单一样。
        assert_eq!(labels(shown[1].members()), ["Duplicate", "Copy Path"]);
        assert!(shown[0].members().is_empty());

        browser.keyboard_modifiers = Modifiers::ALT;
        assert_eq!(labels(&buttons(&browser, None))[1], "Copy Path");
        browser.keyboard_modifiers = Modifiers::default();
        let entries = &mut browser.user_config.context_menus.file_entry.entries;
        for entry in entries {
            entry.visible = false;
        }
        assert_eq!(buttons(&browser, None).len(), 4);
        // 只藏了「复制」那一行：它的成员还能从按钮上展开；成员自己藏了的不出。
        for entry in &mut browser.user_config.context_menus.file_entry.entries {
            entry.visible = entry.item == FileAreaMenuItem::CopyPath;
        }
        let shown = buttons(&browser, None);
        assert_eq!(labels(shown[1].members()), ["Copy Path"]);
    }

    #[test]
    fn the_context_menu_shortcut_asks_the_window_to_open_the_menu() {
        let (mut browser, _) = FileBrowser::new(default_user_config());
        let asked = browser
            .invoke_shortcut(ShortcutAction::OpenContextMenu)
            .into_stream()
            .expect("要交给窗口");
        let first = futures::executor::block_on(asked.into_future()).0;
        assert!(matches!(
            first,
            Some(Action::Request(UiRequest::OpenContextMenu))
        ));
    }

    /// 分栏里点一个文件夹：松开了才在右边开出它那一栏；再选好几个（拖着、按着 Ctrl），开着的栏原样；点了文件收起来。
    #[test]
    fn a_column_opens_only_once_the_choice_settles_and_choosing_several_keeps_it() {
        let (mut browser, _) = FileBrowser::new(default_user_config());
        browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/workspace"));
        browser.tab_mut().entries = [
            ("a", FileKind::Directory),
            ("b", FileKind::File),
            ("c", FileKind::File),
        ]
        .into_iter()
        .map(|(name, kind)| {
            DirectoryEntry::new(
                PathBuf::from("/workspace").join(name),
                kind,
                EntryMetadata::default(),
                false,
            )
        })
        .collect();
        let choose = |browser: &mut FileBrowser, ranges: Vec<Range<usize>>, cursor| {
            let chosen = ListSelection {
                ranges,
                anchor: cursor,
                cursor,
            };
            let message =
                Message::ColumnMarked(BrowserPaneId::PRIMARY, "/workspace".into(), chosen);
            drop(browser.update(message));
        };
        let settle = |browser: &mut FileBrowser| {
            let message = Message::ColumnChoiceSettled(BrowserPaneId::PRIMARY, "/workspace".into());
            drop(browser.update(message));
        };
        let opened = |browser: &FileBrowser| browser.tab().deepest_open_column_directory.clone();

        choose(&mut browser, vec![0..1], Some(0));
        assert_eq!(opened(&browser), None);
        settle(&mut browser);
        assert_eq!(opened(&browser), Some(PathBuf::from("/workspace/a")));

        choose(&mut browser, vec![1..3], Some(2));
        assert_eq!(opened(&browser), Some(PathBuf::from("/workspace/a")));
        assert_eq!(browser.tab().selected_paths.len(), 2);

        choose(&mut browser, vec![1..2], Some(1));
        settle(&mut browser);
        assert_eq!(opened(&browser), None);
    }

    /// 分栏里右键一个文件夹只是标出它：右边开着的栏原样；按在后一栏的空白处，菜单是那一栏的文件夹的。
    #[test]
    fn a_right_click_in_a_column_marks_the_entry_and_leaves_the_open_columns() {
        let (mut browser, _) = FileBrowser::new(default_user_config());
        browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/workspace"));
        browser.tab_mut().entries = ["a", "b"]
            .into_iter()
            .map(|name| {
                DirectoryEntry::new(
                    PathBuf::from("/workspace").join(name),
                    FileKind::Directory,
                    EntryMetadata::default(),
                    false,
                )
            })
            .collect();
        let only = |index: usize| ListSelection {
            ranges: vec![index..index + 1],
            anchor: Some(index),
            cursor: Some(index),
        };
        let pane = BrowserPaneId::PRIMARY;
        let first = PathBuf::from("/workspace");
        drop(browser.update(Message::ColumnMarked(pane, first.clone(), only(0))));
        drop(browser.update(Message::ColumnChoiceSettled(pane, first.clone())));

        drop(browser.update(Message::ColumnMarked(pane, first.clone(), only(1))));
        assert!(browser
            .tab()
            .selected_paths
            .contains(Path::new("/workspace/b")));
        let opened = browser.tab().deepest_open_column_directory.clone();
        assert_eq!(opened.as_deref(), Some(Path::new("/workspace/a")));

        let nothing = ListSelection {
            ranges: Vec::new(),
            anchor: None,
            cursor: None,
        };
        drop(browser.update(Message::ColumnMarked(pane, first, nothing)));
        let rows = browser.list_menu_rows(Some(Path::new("/workspace/a")));
        let creates_here = |row: &MenuRow| {
            matches!(
                row.press_message(),
                Some(Message::CreateDirectory(directory)) if directory == Path::new("/workspace/a")
            )
        };
        assert!(rows
            .iter()
            .any(|row| creates_here(row) || row.members().iter().any(creates_here)));
        assert_eq!(browser.tab().deepest_open_column_directory, opened);
    }

    /// 拖着列头的缝只是跟着变宽，松开才记进设置。
    #[test]
    fn dragging_a_column_edge_keeps_the_widths_only_when_released() {
        let (mut browser, _) = FileBrowser::new(default_user_config());
        let dragged = vec![(crate::model::ListColumnKind::Size, 140.0)];
        drop(browser.update(Message::ListColumnsResized(dragged.clone())));
        let width = |browser: &FileBrowser| {
            browser
                .user_config()
                .list_view_preferences
                .visible_columns()
                .find(|column| column.kind == crate::model::ListColumnKind::Size)
                .map(|column| column.width)
        };
        assert_eq!(width(&browser), Some(140.0));
        assert!(!browser.user_preferences_save_in_flight, "拖着时不写盘");

        drop(browser.update(Message::ListColumnsResizeChosen(dragged)));
        assert!(browser.user_preferences_save_in_flight, "松开时写");
    }
}
