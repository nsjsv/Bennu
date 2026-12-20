//! 回看搜索：按字面找（不是正则），全小写时不分大小写、有大写就分（alacritty 的做法），在整个
//! 回看里找。改字、按上一个/下一个时才算——新输出不自动重算，大量输出时不会一直全文搜。
//! 匹配按网格的绝对行记，回看滚动后照样对得上。

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Direction, Point};
use alacritty_terminal::term::search::{Match, RegexIter, RegexSearch};
use alacritty_terminal::term::Term;

use crate::task::{Task, UiTask};

use super::session::EventProxy;
use crate::app::FileBrowser;
use crate::model::Message;
use crate::ui_request::{TextField, TextSelection, UiRequest};

/// 最多记这么多个匹配：回看一万行里搜一个字母时不至于攒出几十万个。
const MAX_MATCHES: usize = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SearchStep {
    /// 往上，更早的输出。
    Older,
    /// 往下，更新的输出。
    Newer,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct TerminalSearch {
    query: String,
    matches: Vec<Match>,
    current: Option<usize>,
}

impl TerminalSearch {
    pub(crate) fn query(&self) -> &str {
        &self.query
    }

    pub(crate) fn matches(&self) -> &[Match] {
        &self.matches
    }

    pub(crate) fn current(&self) -> Option<&Match> {
        self.matches.get(self.current?)
    }

    /// 「第几个 / 共几个」，从上往下数。
    pub(crate) fn position(&self) -> Option<(usize, usize)> {
        Some((self.current? + 1, self.matches.len()))
    }

    /// 改了要找的字：重新找，当前那个是最下面（最新）的，滚到它露出来。
    pub(crate) fn set_query(&mut self, query: String, term: &mut Term<EventProxy>) {
        self.query = query;
        self.matches = find_all(&self.query, term);
        self.current = self.matches.len().checked_sub(1);
        self.reveal_current(term);
    }

    /// 往上或往下一个（到头绕回另一头）。先按现在的屏幕重找一遍：这期间可能又有了输出。
    pub(crate) fn step(&mut self, step: SearchStep, term: &mut Term<EventProxy>) {
        let previous = self.current().map(|found| *found.start());
        self.matches = find_all(&self.query, term);
        let last = self.matches.len().checked_sub(1);
        self.current = match (previous, step, last) {
            (_, _, None) => None,
            (None, _, last) => last,
            (Some(previous), SearchStep::Older, last) => self
                .matches
                .iter()
                .rposition(|found| *found.start() < previous)
                .or(last),
            (Some(previous), SearchStep::Newer, _) => Some(
                self.matches
                    .iter()
                    .position(|found| *found.start() > previous)
                    .unwrap_or(0),
            ),
        };
        self.reveal_current(term);
    }

    fn reveal_current(&self, term: &mut Term<EventProxy>) {
        if let Some(found) = self.current() {
            term.scroll_to_point(*found.start());
        }
    }
}

impl FileBrowser {
    /// Ctrl+Shift+F：给激活的标签打开搜索条（开着就把焦点放回输入框）。
    pub(crate) fn open_terminal_search(&mut self) -> Task<Message> {
        let Some(session) = self.terminal_panel.active_session_id else {
            return Task::none();
        };
        if self.terminal_panel.search.as_ref().map(|(owner, _)| *owner) != Some(session) {
            self.terminal_panel.search = Some((session, TerminalSearch::default()));
        }
        Task::ui(UiRequest::Focus {
            field: TextField::TerminalSearch,
            selection: TextSelection::Keep,
        })
    }

    pub(super) fn change_terminal_search(&mut self, query: String) {
        let panel = &mut self.terminal_panel;
        let Some((owner, search)) = panel.search.as_mut() else {
            return;
        };
        if let Some(tab) = panel.tabs.iter().find(|tab| tab.session.id == *owner) {
            search.set_query(query, &mut tab.session.emulator.lock());
        }
    }

    pub(super) fn step_terminal_search(&mut self, step: SearchStep) {
        let panel = &mut self.terminal_panel;
        let Some((owner, search)) = panel.search.as_mut() else {
            return;
        };
        if let Some(tab) = panel.tabs.iter().find(|tab| tab.session.id == *owner) {
            search.step(step, &mut tab.session.emulator.lock());
        }
    }
}

fn find_all(query: &str, term: &Term<EventProxy>) -> Vec<Match> {
    if query.is_empty() {
        return Vec::new();
    }
    let Ok(mut regex) = RegexSearch::new(&literal_pattern(query)) else {
        return Vec::new();
    };
    let start = Point::new(term.topmost_line(), Column(0));
    let end = Point::new(term.bottommost_line(), term.last_column());
    RegexIter::new(start, end, Direction::Right, term, &mut regex)
        .take(MAX_MATCHES)
        .collect()
}

/// 把要找的字转成只认字面的正则（正则的特殊字符都加反斜杠）。
fn literal_pattern(query: &str) -> String {
    let mut pattern = String::with_capacity(query.len() * 2);
    for character in query.chars() {
        if "\\.+*?()|[]{}^$#&-~".contains(character) {
            pattern.push('\\');
        }
        pattern.push(character);
    }
    pattern
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal_panel::emulator::tests::{emulator, feed};

    #[test]
    fn it_finds_literally_and_starts_from_the_newest() {
        let emulator = emulator(20, 3);
        // 比屏幕多两行，前面的进了回看。
        feed(&emulator, b"a.c one\r\nabc\r\na.c two\r\nx\r\na.c three");
        let mut term = emulator.lock();
        let mut search = TerminalSearch::default();

        search.set_query("a.c".to_owned(), &mut term);

        assert_eq!(search.matches().len(), 3, "`.` is a dot, not any character");
        assert_eq!(search.position(), Some((3, 3)));
    }

    #[test]
    fn stepping_goes_up_and_down_and_wraps_around() {
        let emulator = emulator(20, 5);
        feed(&emulator, b"hit 1\r\nhit 2\r\nhit 3");
        let mut term = emulator.lock();
        let mut search = TerminalSearch::default();
        search.set_query("hit".to_owned(), &mut term);

        search.step(SearchStep::Older, &mut term);
        assert_eq!(search.position(), Some((2, 3)));
        search.step(SearchStep::Older, &mut term);
        search.step(SearchStep::Older, &mut term);
        assert_eq!(search.position(), Some((3, 3)), "wraps to the newest");
        search.step(SearchStep::Newer, &mut term);
        assert_eq!(search.position(), Some((1, 3)), "wraps to the oldest");
    }

    #[test]
    fn lower_case_ignores_case_and_upper_case_does_not() {
        let emulator = emulator(20, 3);
        feed(&emulator, b"Error error");
        let mut term = emulator.lock();
        let mut search = TerminalSearch::default();
        search.set_query("error".to_owned(), &mut term);
        assert_eq!(search.matches().len(), 2);
        search.set_query("Error".to_owned(), &mut term);
        assert_eq!(search.matches().len(), 1);
    }

}
