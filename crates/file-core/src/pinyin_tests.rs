use super::*;

fn spells(name: &str, typed: &str) -> bool {
    spelled_at_start(name, typed).is_some()
}

#[test]
fn a_name_is_read_whole_or_by_initials() {
    assert!(spells("下载", "xiazai"));
    assert!(spells("下载", "xz"));
    assert!(spells("下載", "xiazai"));
    assert!(spells("工作2024", "gongzuo20"));
    assert!(spells("工作2024", "gz20"));
    assert!(spells("我的 文档", "wodewendang"));
    assert!(spells("我的 文档", "wdwd"));
    assert!(!spells("下载", "xzai"), "两种不混着");
    assert!(!spells("下载", "xiazaim"));
    assert!(!spells("下载", "xzm"));
    assert!(!spells("Report", "re"), "没有汉字的是字面命中");
    assert!(!spells("v2下载", "v2"), "没用上汉字");
}

#[test]
fn every_reading_of_a_character_counts() {
    for (name, typed) in [
        ("音乐", "yinyue"),
        ("快乐", "kuaile"),
        ("重庆", "chongqing"),
        ("重要", "zy"),
        ("银行", "yinhang"),
        ("长城", "changcheng"),
        ("校长", "xiaozhang"),
        ("女装", "nvzhuang"),
        ("女装", "nuzhuang"),
        ("策略", "celve"),
        ("策略", "celue"),
        ("西安", "xian"),
        ("先生", "xian"),
    ] {
        assert!(spells(name, typed), "{name} {typed}");
    }
}

#[test]
fn an_unfinished_last_syllable_still_matches() {
    let run = |typed| spelled_at_start("下载目录", typed);
    let ends_at = |characters: usize, complete| {
        Some(SpelledRun {
            start: 0,
            length: characters * 3,
            complete,
        })
    };
    assert_eq!(run("xi"), ends_at(1, false));
    assert_eq!(run("xia"), ends_at(1, true));
    assert_eq!(run("xiaz"), ends_at(2, false));
    assert_eq!(run("xiazai"), ends_at(2, true));
    assert_eq!(run("xzml"), ends_at(4, true));
}

#[test]
fn runs_are_found_anywhere_in_the_name() {
    let runs: Vec<_> = spelled_runs("2024年度报告（报告）", "baogao")
        .map(|run| (run.start, run.length))
        .collect();
    let first = "2024年度".len();
    assert_eq!(runs, [(first, 6), (first + "报告（".len(), 6)]);
}

#[test]
fn names_are_grouped_by_their_common_reading() {
    for (character, initial) in [
        ('长', Some('c')),
        ('厦', Some('x')),
        ('重', Some('z')),
        ('乐', Some('l')),
        ('愛', Some('a')),
        ('a', None),
        ('あ', None),
        ('🙂', None),
    ] {
        assert_eq!(pinyin_initial(character), initial, "{character}");
    }
}
