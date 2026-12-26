//! 就地改 Markdown 的窗口里查找（Ctrl+F）：找的是原文，藏着的符号、链接的地址也找得到。边打边跳到开始找的地方往后头一处，
//! 选中它、滚到看得见；关了条光标就在那里，接着改。改了字，匹配跟着重新找。

use std::ops::Range;
use std::sync::Arc;

use bennu_preview::text_document::{SearchDirection, SearchQuery};
use bennu_preview::tondo_find_bar::{
    match_color, matches_in, search_bar, SearchBar, SearchBarEvent, Tally,
};
use tondo_ui::markdown::{Draft, Marked};
use tondo_ui::Element;

use super::{Article, MainShell};

/// 选中的字超过这么多字节就不当成要找的：是选来改的一段。
const LONGEST_SEED: usize = 100;

/// 开着的查找。
pub(super) struct Finding {
    /// 匹配在原文里的范围，按先后。
    matches: Arc<[Range<usize>]>,
    current: Option<usize>,
    /// 从原文哪里找起：接着打字时回到这里再找，不从跳到的那处往后漏掉前面的。
    origin: usize,
    /// 第几次要键盘。
    focus_request: u64,
}

impl Finding {
    /// 要找的换了：重新找，跳到开始找的地方往后头一处。光标不在上回跳到的那处就是人挪过了，从那里找起。
    fn search(&mut self, draft: &Draft, sought: &SearchQuery) {
        let selection = draft.selection();
        let jumped = self.current.map(|current| &self.matches[current]);
        if jumped != Some(&selection) {
            self.origin = selection.start;
        }
        self.look_again(draft, sought);
        self.jump(draft, self.origin..self.origin, SearchDirection::Forward);
    }

    /// 上一处、下一处。
    fn step(&mut self, draft: &Draft, direction: SearchDirection) {
        self.jump(draft, draft.selection(), direction);
        self.origin = draft.selection().start;
    }

    /// 匹配照现在的原文重新找，光标不动。
    fn look_again(&mut self, draft: &Draft, sought: &SearchQuery) {
        self.matches = draft.with_source(|source| matches_in(source, sought));
        let selection = draft.selection();
        let starts = |found: &Range<usize>| found.start.cmp(&selection.start);
        let current = self.matches.binary_search_by(starts).ok();
        self.current = current.filter(|current| self.matches[*current] == selection);
    }

    /// 选中 `from` 往后（往前）最近的一处，到头了从另一头接着。
    fn jump(&mut self, draft: &Draft, from: Range<usize>, direction: SearchDirection) {
        let Some(last) = self.matches.len().checked_sub(1) else {
            return;
        };
        let next = match direction {
            SearchDirection::Forward => {
                let next = self.matches.partition_point(|one| one.start < from.end);
                match next > last {
                    true => 0,
                    false => next,
                }
            }
            SearchDirection::Backward => {
                let before = self.matches.partition_point(|one| one.end <= from.start);
                before.checked_sub(1).unwrap_or(last)
            }
        };
        self.current = Some(next);
        draft.select(self.matches[next].clone());
    }
}

impl Article {
    /// 编辑器里标出来的。
    pub(super) fn marked(&self) -> Option<Marked> {
        let finding = self.finding.as_ref()?;
        Some(Marked {
            all: Arc::clone(&finding.matches),
            current: finding.current,
            tint: match_color,
        })
    }

    /// 在编辑器里按了 Ctrl+F：打开查找，已经开着的重新要键盘。选中了几个字就找它。
    pub(super) fn open_search(&mut self) {
        let selection = self.draft.selection();
        let seed = self.draft.with_source(|source| {
            let selected = &source[selection.clone()];
            let fits = (1..=LONGEST_SEED).contains(&selected.len()) && !selected.contains('\n');
            fits.then(|| selected.to_owned())
        });
        if let Some(seed) = seed {
            self.sought.text = seed;
        }
        let asked = self.finding.as_ref().map(|finding| finding.focus_request);
        let finding = self.finding.insert(Finding {
            matches: Arc::from([]),
            current: None,
            origin: selection.start,
            focus_request: asked.map_or(0, |asked| asked + 1),
        });
        finding.search(&self.draft, &self.sought);
    }

    /// 在编辑器里按了 F3；没开着的先打开，找上回找的。
    pub(super) fn step_search(&mut self, direction: SearchDirection) {
        match &mut self.finding {
            Some(finding) => finding.step(&self.draft, direction),
            None => self.open_search(),
        }
    }

    /// 收起查找，键盘回编辑器。
    pub(super) fn close_search(&mut self) {
        self.finding = None;
        self.draft.take_keyboard();
    }

    /// 原文变了。
    pub(super) fn look_again(&mut self) {
        if let Some(finding) = &mut self.finding {
            finding.look_again(&self.draft, &self.sought);
        }
    }

    fn searched(&mut self, event: SearchBarEvent) {
        // 正收起来的条上做的不算。
        let Some(finding) = &mut self.finding else {
            return;
        };
        match event {
            SearchBarEvent::Typed(text) => {
                self.sought.text = text;
                finding.search(&self.draft, &self.sought);
            }
            SearchBarEvent::CaseToggled => {
                self.sought.case_sensitive = !self.sought.case_sensitive;
                finding.search(&self.draft, &self.sought);
            }
            SearchBarEvent::Step(direction) => finding.step(&self.draft, direction),
            // 编辑器里没有行号，Ctrl+G 和又按了 Ctrl+F 一样：全选，等着换个词。
            SearchBarEvent::Reopened | SearchBarEvent::LineWanted => finding.focus_request += 1,
            SearchBarEvent::Closed => self.close_search(),
        }
    }
}

/// 文章上面那一条查找；没开着时没有。
pub(super) fn bar(shell: &MainShell, article: &Article) -> Option<Element<MainShell>> {
    let window = article.window;
    let finding = article.finding.as_ref()?;
    let tally = Tally {
        ordinal: finding.current.map(|current| current + 1),
        total: finding.matches.len(),
    };
    let bar = SearchBar {
        query: article.sought.clone(),
        status: match article.sought.text.is_empty() {
            true => String::new(),
            false => tally.label(),
        },
        found: tally.total > 0,
        focus_request: finding.focus_request,
    };
    let symbol = |symbol| shell.pictures.symbol(symbol);
    let act = move |shell: &mut MainShell, event| shell.article(window).searched(event);
    Some(search_bar(bar, symbol, act))
}
