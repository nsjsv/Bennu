//! 打字跳转：在文件列表里直接打字，跳到名字以所打内容开头的项。主程序和文件选择器共用
//! 同一份缓冲规则和匹配规则。
//!
//! - 停 [`RESET_AFTER`] 不打字，下一次输入重新开始（惰性过期，不需要定时器）。
//! - 同一个字母连打（`aaa`）在以它开头的项之间轮流跳。
//! - 名字里的汉字打拼音也算，全拼、首字母都行：`xiazai`、`xz` 匹配“下载”。

use std::borrow::Cow;
use std::time::{Duration, Instant};

use crate::pinyin::spelled_at_start;

pub const RESET_AFTER: Duration = Duration::from_millis(1000);

#[derive(Debug, Clone, Default)]
pub struct TypeAheadBuffer {
    typed: String,
    deadline: Option<Instant>,
}

/// 这一次输入之后要找什么。都是小写。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeAheadQuery {
    /// 名字（或它的拼音）以它开头；从当前项开始找，当前项还匹配就不动。
    Prefix(String),
    /// 同一个字母连打：从当前项的下一项开始，找下一个以它开头的。
    Cycle(char),
}

/// 打的字对上了一个名字开头的多少个字节。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LandedOn {
    /// 名字开头就是这几个字。
    Letters(usize),
    /// 名字开头几个字的拼音是它们。
    Spelling(usize),
}

impl TypeAheadQuery {
    /// 名字开头要是什么。
    fn needle(&self) -> Cow<'_, str> {
        match self {
            Self::Prefix(needle) => Cow::Borrowed(needle),
            Self::Cycle(letter) => Cow::Owned(letter.to_string()),
        }
    }
}

impl TypeAheadBuffer {
    pub fn push(&mut self, typed: char, now: Instant) -> TypeAheadQuery {
        if self.deadline.is_none_or(|deadline| deadline <= now) {
            self.typed.clear();
        }
        self.typed.extend(typed.to_lowercase());
        self.deadline = Some(now + RESET_AFTER);
        let sought = self.sought();
        if sought.len() < self.typed.len() {
            TypeAheadQuery::Cycle(sought.chars().next().expect("刚打了一个"))
        } else {
            TypeAheadQuery::Prefix(sought.to_owned())
        }
    }

    /// 要找的名字开头是什么，给界面写：同一个字母连打找的是它一个；没在打字时是空的。
    pub fn sought(&self) -> &str {
        let mut letters = self.typed.chars();
        match letters.next() {
            Some(first) if letters.all(|letter| letter == first) => &self.typed[..first.len_utf8()],
            Some(_) | None => &self.typed,
        }
    }

    /// 正打着的字有没有落在 `name` 上，给人看对上的是哪几个字。找不到时还停在原来那一项，那就没有。
    pub fn landed_on(&self, name: &str) -> Option<LandedOn> {
        let needle = self.sought();
        let mut lowered = String::new();
        let end = name.char_indices().find_map(|(at, letter)| {
            lowered.extend(letter.to_lowercase());
            (lowered.len() >= needle.len()).then_some(at + letter.len_utf8())
        });
        match end.filter(|_| lowered.starts_with(needle)) {
            Some(end) => Some(LandedOn::Letters(end)),
            None => {
                spelled_at_start(name, needle).map(|run| LandedOn::Spelling(run.start + run.length))
            }
        }
    }

    pub fn clear(&mut self) {
        self.typed.clear();
        self.deadline = None;
    }

    /// 过了截止时刻就清空；返回清没清。
    pub fn expire(&mut self, now: Instant) -> bool {
        let expired = self.deadline.is_some_and(|deadline| deadline <= now);
        if expired {
            self.clear();
        }
        expired
    }

    /// 还在打的内容（给界面显示）；没在打字时为空。
    pub fn typed(&self) -> &str {
        &self.typed
    }

    pub fn is_active(&self, now: Instant) -> bool {
        !self.typed.is_empty() && self.deadline.is_some_and(|deadline| deadline > now)
    }
}

/// 在按显示顺序排的 `count` 个名字里找匹配项的下标，到末尾绕回开头。`current` 是当前项的下标。
/// 名字按下标现取：目录可能有几万项，从当前项往后找通常几步就到，不必先把名字全列出来。
pub fn find_match<'n>(
    count: usize,
    name: impl Fn(usize) -> Cow<'n, str>,
    current: Option<usize>,
    query: &TypeAheadQuery,
) -> Option<usize> {
    if count == 0 {
        return None;
    }
    let start = match query {
        TypeAheadQuery::Prefix(_) => current.unwrap_or(0),
        TypeAheadQuery::Cycle(_) => current.map_or(0, |index| index + 1),
    };
    let needle = query.needle();
    (0..count)
        .map(|offset| (start + offset) % count)
        .find(|index| name_matches(&name(*index), &needle))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchDirection {
    Forward,
    Backward,
}

/// 从当前项的下一项（或上一项）起找下一个匹配 `needle` 的名字，到头绕回；用来重复上一次跳转。
pub fn find_adjacent_match<'n>(
    count: usize,
    name: impl Fn(usize) -> Cow<'n, str>,
    current: Option<usize>,
    needle: &str,
    direction: MatchDirection,
) -> Option<usize> {
    if count == 0 {
        return None;
    }
    let needle = needle.to_lowercase();
    let start = current.unwrap_or(match direction {
        MatchDirection::Forward => count - 1,
        MatchDirection::Backward => 0,
    });
    (1..=count)
        .map(|offset| match direction {
            MatchDirection::Forward => (start + offset) % count,
            MatchDirection::Backward => (start + count - offset % count) % count,
        })
        .find(|index| name_matches(&name(*index), &needle))
}

/// 名字小写后以 `needle` 开头，或者开头几个字的拼音是它。
pub fn name_matches(name: &str, needle: &str) -> bool {
    // 纯 ASCII 的名字逐字节比，不为每个名字分配一份小写串（没有匹配时一路比到底）。
    if name.is_ascii() {
        return name
            .as_bytes()
            .get(..needle.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(needle.as_bytes()));
    }
    name.to_lowercase().starts_with(needle) || spelled_at_start(name, needle).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query(buffer: &mut TypeAheadBuffer, typed: &str, now: Instant) -> TypeAheadQuery {
        let mut last = None;
        for character in typed.chars() {
            last = Some(buffer.push(character, now));
        }
        last.expect("something was typed")
    }

    #[test]
    fn typing_builds_a_prefix_and_resets_after_a_pause() {
        let start = Instant::now();
        let mut buffer = TypeAheadBuffer::default();
        assert_eq!(
            query(&mut buffer, "Re", start),
            TypeAheadQuery::Prefix("re".to_owned())
        );
        assert!(buffer.is_active(start));
        assert_eq!(
            buffer.push('p', start + RESET_AFTER / 2),
            TypeAheadQuery::Prefix("rep".to_owned())
        );
        let later = start + RESET_AFTER * 3;
        assert!(!buffer.is_active(later));
        assert_eq!(
            buffer.push('x', later),
            TypeAheadQuery::Prefix("x".to_owned())
        );
        assert!(buffer.expire(later + RESET_AFTER));
        assert_eq!(buffer.typed(), "");
    }

    #[test]
    fn the_same_letter_typed_again_cycles() {
        let now = Instant::now();
        let mut buffer = TypeAheadBuffer::default();
        assert_eq!(query(&mut buffer, "aa", now), TypeAheadQuery::Cycle('a'));
        assert_eq!(query(&mut buffer, "a", now), TypeAheadQuery::Cycle('a'));
        assert_eq!(
            buffer.push('b', now),
            TypeAheadQuery::Prefix("aaab".to_owned())
        );
    }

    #[test]
    fn prefixes_match_case_insensitively_and_by_pinyin() {
        assert!(name_matches("Report.pdf", "rep"));
        assert!(!name_matches("my report", "rep"));
        assert!(name_matches("下载", "xz"));
        assert!(name_matches("下载", "xiazai"));
        assert!(name_matches("下载", "xiaz"));
        assert!(name_matches("下载", "x"));
        assert!(name_matches("下载", "下"));
        assert!(name_matches("我的 文档", "wdw"));
        assert!(name_matches("工作2024", "gz20"));
        assert!(!name_matches("下载", "xzz"));
        assert!(name_matches("Ärger", "ä"));
    }

    /// 给人看对上的是哪几个字：名字原来的大小写，汉字的拼音，同一个字母连打的只算一个。
    #[test]
    fn what_was_typed_points_at_the_letters_it_landed_on() {
        let now = Instant::now();
        let landed = |typed: &str, name: &str| {
            let mut buffer = TypeAheadBuffer::default();
            query(&mut buffer, typed, now);
            buffer.landed_on(name)
        };
        assert_eq!(landed("rep", "Report.pdf"), Some(LandedOn::Letters(3)));
        assert_eq!(landed("aaa", "Apple"), Some(LandedOn::Letters(1)));
        assert_eq!(landed("ä", "Ärger"), Some(LandedOn::Letters(2)));
        assert_eq!(landed("下", "下载"), Some(LandedOn::Letters(3)));
        assert_eq!(landed("xz", "下载 2026"), Some(LandedOn::Spelling(6)));
        assert_eq!(landed("xia", "下载"), Some(LandedOn::Spelling(3)));
        assert_eq!(landed("reports", "Report"), None);
        assert_eq!(landed("x", ""), None);
    }

    #[test]
    fn matches_start_at_the_current_item_and_wrap() {
        let names = ["apple", "banana", "avocado", "cherry", "apricot"];
        let prefix = |needle: &str| TypeAheadQuery::Prefix(needle.to_owned());
        let find_match = |_: &[&str; 5], current, query: &TypeAheadQuery| {
            find_match(
                names.len(),
                |index| Cow::Borrowed(names[index]),
                current,
                query,
            )
        };

        assert_eq!(find_match(&names, None, &prefix("a")), Some(0));
        assert_eq!(find_match(&names, Some(2), &prefix("a")), Some(2));
        assert_eq!(find_match(&names, Some(3), &prefix("a")), Some(4));
        assert_eq!(find_match(&names, Some(1), &prefix("z")), None);

        assert_eq!(
            find_match(&names, Some(0), &TypeAheadQuery::Cycle('a')),
            Some(2)
        );
        assert_eq!(
            find_match(&names, Some(4), &TypeAheadQuery::Cycle('a')),
            Some(0)
        );
    }

    #[test]
    fn adjacent_matches_skip_the_current_item_both_ways() {
        let names = ["apple", "banana", "avocado", "cherry", "apricot"];
        let find_adjacent_match = |_: &[&str; 5], current, needle, direction| {
            find_adjacent_match(
                names.len(),
                |index| Cow::Borrowed(names[index]),
                current,
                needle,
                direction,
            )
        };
        let next = |current| find_adjacent_match(&names, current, "a", MatchDirection::Forward);
        let previous =
            |current| find_adjacent_match(&names, current, "a", MatchDirection::Backward);

        assert_eq!(next(Some(0)), Some(2));
        assert_eq!(next(Some(4)), Some(0));
        assert_eq!(next(None), Some(0));
        assert_eq!(previous(Some(2)), Some(0));
        assert_eq!(previous(Some(0)), Some(4));
        assert_eq!(
            find_adjacent_match(&names, Some(1), "Z", MatchDirection::Forward),
            None
        );
    }
}
