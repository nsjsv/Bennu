//! 名字差不多的：字面、拼音都没有找到时才用。搜的字母在名字里按先后都有就算，中间可以跳过几个（`rdme` 找到
//! `readme`，`tdmain` 找到 `tondo_main`）；跳得太碎的不要，不然几个字母差不多哪个名字都对得上。

use std::ops::Range;

use nucleo_matcher::pattern::{Atom, AtomKind, CaseMatching, Normalization};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use unicode_segmentation::UnicodeSegmentation;

use crate::text_matching::SearchTerms;

/// 最少几个字母才猜：再短的，隔开了哪儿都有。汉字这类一个字就是一个意思，两个就行。
const FEWEST_LETTERS: usize = 3;
const FEWEST_CHARACTERS: usize = 2;
/// 至少要有「一字不差」的几成分。
const LEAST_PERCENT: u32 = 75;

/// 一次查询的词，和反复用的缓冲。
pub struct SimilarNames {
    terms: Vec<SimilarTerm>,
    matcher: Matcher,
    characters: Vec<char>,
}

struct SimilarTerm {
    atom: Atom,
    least_score: u32,
}

impl SimilarNames {
    /// `None`：没有词，或者有的词太短，猜不了。
    pub fn new(search_terms: &SearchTerms) -> Option<Self> {
        let mut matcher = Matcher::new(Config::DEFAULT.match_paths());
        let mut characters = Vec::new();
        let mut terms = Vec::new();
        for word in search_terms.iter() {
            let fewest = match word.is_ascii() {
                true => FEWEST_LETTERS,
                false => FEWEST_CHARACTERS,
            };
            if word.graphemes(true).count() < fewest {
                return None;
            }
            let (ignore_case, smart) = (CaseMatching::Ignore, Normalization::Smart);
            let atom = Atom::new(word, ignore_case, smart, AtomKind::Fuzzy, false);
            let whole = atom.score(Utf32Str::new(word, &mut characters), &mut matcher);
            let whole = u32::from(whole.expect("一个词和它自己对得上"));
            terms.push(SimilarTerm {
                atom,
                least_score: (whole * LEAST_PERCENT).div_ceil(100),
            });
        }
        (!terms.is_empty()).then_some(Self {
            terms,
            matcher,
            characters,
        })
    }

    /// 有多像，越大越像；差得远的没有。
    pub fn score(&mut self, display_name: &str) -> Option<u32> {
        let name = Utf32Str::new(display_name, &mut self.characters);
        let mut total = 0;
        for term in &self.terms {
            let score = u32::from(term.atom.score(name, &mut self.matcher)?);
            if score < term.least_score {
                return None;
            }
            total += score;
        }
        Some(total)
    }

    /// 名字里对上的那些字（字节，从前往后，挨着的并成一段）。
    pub fn matched_ranges(&mut self, display_name: &str) -> Vec<Range<usize>> {
        let name = Utf32Str::new(display_name, &mut self.characters);
        let mut matched = Vec::new();
        for term in &self.terms {
            term.atom.indices(name, &mut self.matcher, &mut matched);
        }
        matched.sort_unstable();
        matched.dedup();
        let mut matched = matched.into_iter().peekable();
        let mut ranges: Vec<Range<usize>> = Vec::new();
        for (index, (start, grapheme)) in display_name.grapheme_indices(true).enumerate() {
            if matched.next_if_eq(&(index as u32)).is_none() {
                continue;
            }
            let end = start + grapheme.len();
            match ranges.last_mut() {
                Some(last) if last.end == start => last.end = end,
                _ => ranges.push(start..end),
            }
        }
        ranges
    }
}

#[cfg(test)]
#[path = "similar_names_tests.rs"]
mod tests;
