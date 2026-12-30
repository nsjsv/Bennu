//! Tab、Shift+Tab 在原文上做什么。

use super::*;

/// `marked` 里 `[`、`]` 是选中的两头，`|` 是光标（表格里的光标写 `^`）；没有要做的返回原样。
fn press(
    marked: &str,
    within: Within,
    key: impl Fn(&str, Range<usize>) -> Option<Rewrite>,
) -> String {
    let caret = if within == Within::Table { '^' } else { '|' };
    let (source, selection) = match marked.find(caret) {
        Some(at) => (marked.replacen(caret, "", 1), at..at),
        None => {
            let start = marked.find('[').expect("标了选中");
            let source = marked.replacen('[', "", 1);
            let end = source.find(']').expect("标了选中的末尾");
            (source.replacen(']', "", 1), start..end)
        }
    };
    let Some(rewrite) = key(&source, selection) else {
        return marked.to_owned();
    };
    let mut text = source;
    text.replace_range(rewrite.range, &rewrite.text);
    match rewrite.select {
        select if select.is_empty() => text.insert(select.start, caret),
        select => {
            text.insert(select.end, ']');
            text.insert(select.start, '[');
        }
    }
    text
}

fn tab_in(marked: &str, within: Within) -> String {
    press(marked, within, |source, selection| {
        tab(source, selection, within, source.len())
    })
}

fn back_tab_in(marked: &str, within: Within) -> String {
    press(marked, within, |source, selection| {
        back_tab(source, selection, within)
    })
}

#[test]
fn tab_puts_a_list_item_under_the_one_above_and_shift_tab_takes_it_out() {
    for (outside, inside) in [
        ("- a\n- b|", "- a\n  - b|"),
        ("- a\n- |b\n- c", "- a\n  - |b\n- c"),
        ("- [ ] a\n- [ ] b|", "- [ ] a\n  - [ ] b|"),
        ("1. a\n2. b|", "1. a\n   1. b|"),
        ("1. a\n   1. x\n2. b|", "1. a\n   1. x\n   2. b|"),
        ("> - a\n> - b|", "> - a\n>   - b|"),
        ("- a\n\n- b|", "- a\n\n  - b|"),
        // 底下的跟着走，后面并排的不动。
        (
            "- a\n- b|\n  - c\n    d\n- e",
            "- a\n  - b|\n    - c\n      d\n- e",
        ),
        ("- a\n- [b\n- c]\n- d", "- a\n  - [b\n  - c]\n- d"),
    ] {
        assert_eq!(tab_in(outside, Within::Text), inside);
        assert_eq!(back_tab_in(inside, Within::Text), outside);
    }
}

/// 没有上级能收的、最外面的、不是列表的都不动：光标还在原处，不插空格。
#[test]
fn tab_leaves_what_has_nowhere_to_go() {
    for still in ["- a|", "- a\n  - b|", "text|", "|", "- a\n\ntext\n\n- b|"] {
        assert_eq!(tab_in(still, Within::Text), still);
    }
    for still in ["- a|", "text|", "    |code"] {
        assert_eq!(back_tab_in(still, Within::Text), still);
    }
}

#[test]
fn tab_in_code_indents_the_way_the_code_does() {
    assert_eq!(
        tab_in("```\nif x|\n```", Within::Code),
        "```\nif x    |\n```"
    );
    assert_eq!(tab_in("```\n\ta\n|b", Within::Code), "```\n\ta\n\t|b");
    assert_eq!(tab_in("[a\n\nb]", Within::Code), "    [a\n\n    b]");
    assert_eq!(back_tab_in("    [a\n\tb\n  c]", Within::Code), "[a\nb\nc]");
    assert_eq!(back_tab_in("  |  a", Within::Code), "|a");
}

#[test]
fn tab_walks_the_cells_of_a_table() {
    let mut table = "| a^ | b |\n|---|---|\n|  | x\\|y |".to_owned();
    let mut walked = Vec::new();
    for _ in 0..4 {
        table = tab_in(&table, Within::Table);
        walked.push(table.clone());
    }
    assert_eq!(
        walked,
        [
            "| a | b^ |\n|---|---|\n|  | x\\|y |",
            "| a | b |\n|---|---|\n| ^ | x\\|y |",
            "| a | b |\n|---|---|\n|  | x\\|y^ |",
            "| a | b |\n|---|---|\n|  | x\\|y^ |",
        ]
    );
    assert_eq!(back_tab_in(&walked[2], Within::Table), walked[1]);
    assert_eq!(back_tab_in(&walked[1], Within::Table), walked[0]);
    assert_eq!(
        tab_in("a^ | b\n--|--\n1 | 2", Within::Table),
        "a | b^\n--|--\n1 | 2"
    );
}
