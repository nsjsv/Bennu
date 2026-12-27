use super::*;
use crate::text_matching::normalize_search_text;

fn score(query: &str, name: &str) -> Option<u32> {
    SimilarNames::new(&SearchTerms::parse(query))
        .unwrap()
        .score(name)
}

/// 少打的、跳着打的、分隔符没打的都找得到；字母散在各处的不算。
#[test]
fn letters_skipped_in_a_name_still_find_it() {
    for (query, name) in [
        ("rdme", "README.md"),
        ("confg", "config"),
        ("tdmain", "tondo_main"),
        ("cargolck", "Cargo.lock"),
        ("pkgbld", "PKGBUILD"),
        ("mainrs", "main.rs"),
        ("confg toml", "config.toml"),
        ("项目计", "项目的计划书.docx"),
    ] {
        assert!(score(query, name).is_some(), "{query} 找 {name}");
    }
    for (query, name) in [
        ("hello", "chapter_melted_all_over"),
        ("confg", "complete_overflowing"),
        ("confg toml", "config.json"),
        ("report", "reprot"),
    ] {
        assert_eq!(score(query, name), None, "{query} 不找 {name}");
    }
}

/// 索引先拿它筛一遍再打分：打分认得的都得放过去。
#[test]
fn whatever_scores_has_its_letters_in_order() {
    for (query, name) in [
        ("rdme", "README.md"),
        ("lodz", "łódź.txt"),
        ("smorre", "Smørrebrød"),
    ] {
        assert!(score(query, name).is_some(), "{query} 找 {name}");
        let terms = SearchTerms::parse(query);
        let search_name = normalize_search_text(name);
        assert!(terms
            .iter()
            .all(|term| letters_in_order(term, &search_name)));
    }
    assert!(!letters_in_order("lodz", "łod.txt"));
}

/// 隔得少的更像。
#[test]
fn fewer_skipped_letters_score_higher() {
    assert!(score("confg", "config") > score("confg", "con_fig"));
}

/// 太短的隔开了哪儿都有，不猜。
#[test]
fn a_short_word_is_not_guessed() {
    for query in ["", "ab", "图", "confg ab"] {
        assert!(
            SimilarNames::new(&SearchTerms::parse(query)).is_none(),
            "{query}"
        );
    }
}

#[test]
fn the_letters_that_matched_are_marked() {
    let marked = |query: &str, name: &'static str| -> Vec<&'static str> {
        SimilarNames::new(&SearchTerms::parse(query))
            .unwrap()
            .matched_ranges(name)
            .into_iter()
            .map(|range| &name[range])
            .collect()
    };
    assert_eq!(marked("confg", "Config.toml"), ["Conf", "g"]);
    assert_eq!(marked("项目计", "项目的计划.docx"), ["项目", "计"]);
}
