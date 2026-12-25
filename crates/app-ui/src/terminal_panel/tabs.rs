//! 终端标签:数据模型、纯逻辑(重排/相邻激活)与 [`FileBrowser`] 上的标签管理。
//!
//! 拖拽复刻主区标签的状态机:按下先激活,移动超过激活距离才算拖拽,
//! 拖到其他标签上立即换位,被挤开的标签播放位移动画。

use std::path::{Path, PathBuf};

use crate::task::Task;

use super::session::{SessionId, TerminalSession};
use super::FileBrowser;
use crate::model::Message;
use file_operations::CommandInvocation;

/// 单个终端标签:一个 PTY 会话 + 标签条展示所需的元数据。
pub(crate) struct TerminalTab {
    pub(crate) session: TerminalSession,
    /// shell 所在的目录：读线程从 /proc 报上来的，或者刚叫它 cd 去的;驱动标签标题。
    pub(crate) directory: PathBuf,
    /// 非激活期间收到过输出,标签标题旁显示小圆点。
    pub(crate) has_unread_output: bool,
    pub(crate) program: TabProgram,
}

/// 标签里跑的是什么。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TabProgram {
    /// 交互 shell：跟文件区互相跟着换目录；cd 那一行按它认的引号写。
    Shell(super::follow::ShellQuoting),
    /// 超级输入框执行的一条命令：不跟着换目录，往它的输入里打 `cd` 会打进程序里。
    Command,
}

/// 拖拽换位后的会话顺序;被拖标签不存在或与目标相同时返回 `None`。
pub(crate) fn reordered_session_ids(
    ids: &[SessionId],
    dragged: SessionId,
    entered: SessionId,
) -> Option<Vec<SessionId>> {
    if dragged == entered {
        return None;
    }
    let dragged_index = ids.iter().position(|id| *id == dragged)?;
    let entered_index = ids.iter().position(|id| *id == entered)?;
    let mut reordered = ids.to_vec();
    let dragged_id = reordered.remove(dragged_index);
    reordered.insert(entered_index, dragged_id);
    Some(reordered)
}

/// 关闭后应激活的相邻会话:优先左邻,其次右邻(与主区标签一致)。
pub(crate) fn adjacent_session_id(ids: &[SessionId], closing: SessionId) -> Option<SessionId> {
    let closing_index = ids.iter().position(|id| *id == closing)?;
    ids[..closing_index]
        .iter()
        .rev()
        .chain(ids[closing_index + 1..].iter())
        .copied()
        .next()
}

impl FileBrowser {
    /// 新建终端标签:始终拉起新 shell;面板收起时先展开。
    pub(crate) fn add_terminal_tab(&mut self) -> Task<Message> {
        let directory = self.terminal_panel_spawn_directory();
        let was_expanded = self.terminal_panel.expanded;
        if !was_expanded {
            self.terminal_panel.expand(self.main_window_height);
        }
        let height = self.terminal_panel.height;
        if self.spawn_terminal_tab_in_directory(directory, height) {
            self.terminal_panel.focused = true;
            // 标签数跨过 1↔2 边界时标签条出现/消失,画布高度变化,其余标签随之重算。
            self.sync_terminal_panel_size();
        } else {
            self.terminal_panel.expanded = was_expanded;
        }
        Task::none()
    }

    /// 在指定目录拉起新标签并激活；起不来时说为什么，返回 `false`。
    pub(super) fn spawn_terminal_tab_in_directory(
        &mut self,
        directory: PathBuf,
        rows_height: f32,
    ) -> bool {
        let columns = self.terminal_panel_grid_columns();
        // 行数按落位后的标签数取:第二个标签会让标签条出现,画布变矮。
        let tab_strip_visible =
            super::view::tab_strip_visible_for_tab_count(self.terminal_panel.tabs.len() + 1);
        let rows = super::terminal_panel_canvas_rows(rows_height, tab_strip_visible);
        let program = self.terminal_panel_shell();
        let quoting = super::follow::ShellQuoting::of(Path::new(&program));
        let shell = CommandInvocation {
            program: program.into(),
            arguments: Vec::new(),
            working_directory: directory.clone(),
        };
        let session_id = self.terminal_panel.take_session_id();

        match super::session::spawn_terminal_session(
            session_id,
            &shell,
            super::emulator_dimensions(columns, rows),
            self.terminal_panel.events.sender(),
        ) {
            Ok(spawned) => {
                self.terminal_panel.tabs.push(TerminalTab {
                    session: spawned,
                    directory: directory.clone(),
                    has_unread_output: false,
                    program: TabProgram::Shell(quoting),
                });
                self.terminal_panel.active_session_id = Some(session_id);
                // 新 shell 已在目标目录,快照同步,避免紧接着注入一次 cd。
                self.terminal_panel.follow_target_snapshot = Some(directory);
                true
            }
            Err(error) => {
                self.show_global_error(error);
                false
            }
        }
    }

    /// 关闭一个终端标签并挂断其 shell;关掉激活标签后激活相邻标签,
    /// 关掉最后一个标签则收起面板(等同 shell 自己 exit 的语义)。
    pub(crate) fn close_terminal_tab(&mut self, session_id: SessionId) -> Task<Message> {
        let Some(index) = self
            .terminal_panel
            .tabs
            .iter()
            .position(|tab| tab.session.id == session_id)
        else {
            return Task::none();
        };
        let ids: Vec<SessionId> = self
            .terminal_panel
            .tabs
            .iter()
            .map(|tab| tab.session.id)
            .collect();

        // 丢掉会话就是挂断它（`TerminalSession` 的 Drop）。
        drop(self.terminal_panel.tabs.remove(index));
        if self.terminal_panel.active_session_id == Some(session_id) {
            self.terminal_panel.active_session_id = None;
            self.terminal_panel.focused = false;
            if let Some(adjacent) = adjacent_session_id(&ids, session_id) {
                self.select_terminal_tab(adjacent);
            } else if self.terminal_panel.expanded {
                self.terminal_panel.expanded = false;
                self.terminal_panel.follow_target_snapshot = None;
            }
        }
        // 关到 1 个标签时标签条隐藏、画布变高,存留标签随之重算。
        self.sync_terminal_panel_size();
        Task::none()
    }

    /// 快捷键关闭当前激活标签;没有标签时是空操作。
    pub(crate) fn close_active_terminal_tab_via_shortcut(&mut self) -> Task<Message> {
        match self.terminal_panel.active_session_id {
            Some(session_id) => self.close_terminal_tab(session_id),
            None => Task::none(),
        }
    }

    /// 激活标签:清未读圆点、同步当前面板尺寸、接管键盘焦点。
    pub(crate) fn select_terminal_tab(&mut self, session_id: SessionId) {
        let columns = self.terminal_panel_grid_columns();
        let rows = super::terminal_panel_canvas_rows(
            self.terminal_panel.height,
            self.terminal_panel.tab_strip_visible(),
        );
        let Some(tab) = self
            .terminal_panel
            .tabs
            .iter_mut()
            .find(|tab| tab.session.id == session_id)
        else {
            return;
        };
        tab.has_unread_output = false;
        tab.session
            .resize(super::emulator_dimensions(columns, rows));
        if self.terminal_panel.active_session_id != Some(session_id) {
            self.terminal_panel.search = None;
        }
        self.terminal_panel.active_session_id = Some(session_id);
        self.terminal_panel.focused = true;
    }

    /// 把 `dragged` 挪到 `entered` 现在的位置上（先拿出来再插进去）。两个是同一个、有一个已经关掉了（拖着的时候
    /// shell 退出了）时不挪，返回 `false`。
    pub(crate) fn move_terminal_tab_onto(
        &mut self,
        dragged: SessionId,
        entered: SessionId,
    ) -> bool {
        let ids: Vec<SessionId> = self
            .terminal_panel
            .tabs
            .iter()
            .map(|tab| tab.session.id)
            .collect();
        let Some(new_ids) = reordered_session_ids(&ids, dragged, entered) else {
            return false;
        };
        // new_ids 是现有 id 的一个排列,按它重建 tabs;swap_remove 配合
        // 每次重新 position,避免维护删除后的索引偏移。
        let mut remaining = std::mem::take(&mut self.terminal_panel.tabs);
        let mut reordered_tabs = Vec::with_capacity(remaining.len());
        for id in &new_ids {
            let position = remaining
                .iter()
                .position(|tab| tab.session.id == *id)
                .expect("reordered ids come from the live tab list");
            reordered_tabs.push(remaining.swap_remove(position));
        }
        self.terminal_panel.tabs = reordered_tabs;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn browser_running(shell: &str) -> FileBrowser {
        let mut config = crate::config::default_user_config();
        config.terminal_shell = shell.to_owned();
        FileBrowser::new(config).0
    }

    /// 起不来的说为什么，收着的面板不打开一个空的；已经开着的照旧。
    #[test]
    fn a_shell_that_cannot_start_says_why_and_opens_no_empty_panel() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let _runtime = runtime.enter();
        for open in [
            FileBrowser::toggle_terminal_panel,
            FileBrowser::add_terminal_tab,
        ] {
            let mut browser = browser_running("/no/such/shell");
            drop(open(&mut browser));

            assert!(!browser.terminal_panel.expanded && !browser.terminal_panel.focused);
            assert!(browser.terminal_panel.tabs.is_empty());
            let error = browser.current_error().expect("说了为什么");
            assert!(error.contains("shell"), "{error}");
        }

        let mut browser = browser_running("/bin/sh");
        drop(browser.toggle_terminal_panel());
        let missing = Message::TerminalShellSelected("/no/such/shell".to_owned());
        drop(browser.update(missing));
        drop(browser.add_terminal_tab());
        assert!(browser.terminal_panel.expanded && browser.terminal_panel.focused);
        assert_eq!(browser.terminal_panel.tabs.len(), 1);
        assert!(browser.current_error().is_some());
    }

    fn ids(count: u64) -> Vec<SessionId> {
        (1..=count).collect()
    }

    #[test]
    fn reorder_moves_tab_in_both_directions() {
        let list = ids(4);
        // 向左拖(3 → 1 的位置):与主区标签同语义,先移除再按原 index 插入
        assert_eq!(reordered_session_ids(&list, 3, 1), Some(vec![3, 1, 2, 4]));
        // 向右拖(1 → 4 的位置):落在目标槽位,中间标签整体左移
        assert_eq!(reordered_session_ids(&list, 1, 4), Some(vec![2, 3, 4, 1]));
    }

    #[test]
    fn reorder_rejects_same_tab_and_unknown_ids() {
        let list = ids(3);
        assert_eq!(reordered_session_ids(&list, 2, 2), None);
        assert_eq!(reordered_session_ids(&list, 9, 1), None);
        assert_eq!(reordered_session_ids(&list, 1, 9), None);
    }

    /// Tondo 画的标签条拖完松手：拖的那个落在另一个的位置上；拖着的时候有一个关掉了（shell 退出）就不挪。
    #[tokio::test]
    async fn a_dropped_tab_takes_the_place_of_the_one_it_landed_on() {
        let folder = tempfile::tempdir().unwrap();
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        for id in [1, 2, 3] {
            let session = super::super::session::spawn_terminal_session(
                id,
                &file_operations::CommandInvocation {
                    program: "/bin/sh".into(),
                    arguments: vec!["-c".into(), "sleep 5".into()],
                    working_directory: folder.path().to_path_buf(),
                },
                super::super::emulator_dimensions(80, 24),
                browser.terminal_panel.events.sender(),
            )
            .unwrap();
            browser.terminal_panel.tabs.push(TerminalTab {
                session,
                directory: folder.path().to_path_buf(),
                has_unread_output: false,
                program: TabProgram::Command,
            });
        }
        let order = |browser: &FileBrowser| -> Vec<SessionId> {
            browser
                .terminal_panel
                .tabs
                .iter()
                .map(|tab| tab.session.id)
                .collect()
        };
        let dropped = |browser: &mut FileBrowser, dragged, onto| {
            drop(browser.update(crate::model::Message::TerminalPanel(
                super::super::TerminalPanelMessage::TabDropped(dragged, onto),
            )));
        };
        dropped(&mut browser, 1, 3);
        assert_eq!(order(&browser), vec![2, 3, 1]);
        dropped(&mut browser, 1, 2);
        assert_eq!(order(&browser), vec![1, 2, 3]);
        dropped(&mut browser, 9, 2);
        assert_eq!(order(&browser), vec![1, 2, 3], "关掉了的不挪");
    }

    #[test]
    fn adjacent_prefers_left_neighbor_then_right() {
        let list = ids(4);
        assert_eq!(adjacent_session_id(&list, 2), Some(1));
        assert_eq!(adjacent_session_id(&list, 4), Some(3));
        assert_eq!(adjacent_session_id(&list, 1), Some(2));
        assert_eq!(adjacent_session_id(&[42], 42), None);
    }
}
