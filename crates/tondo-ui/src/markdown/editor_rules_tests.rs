//! 回车、加粗、斜体在原文上做什么。

use super::*;

/// 在 `marked` 里 `|` 的地方按回车（`|` 拿掉以后是原文），返回改完的原文，光标处还是 `|`。
fn press_enter(marked: &str, within: Within) -> String {
    let caret = marked.find('|').expect("标了光标");
    let source = marked.replacen('|', "", 1);
    let end = line_end(&source, caret);
    apply(&source, enter(&source, caret, within, end))
}

fn apply(source: &str, rewrite: Rewrite) -> String {
    let mut text = source.to_owned();
    text.replace_range(rewrite.range.clone(), &rewrite.text);
    let (start, end) = (rewrite.select.start, rewrite.select.end);
    match start == end {
        true => text.insert(start, '|'),
        false => {
            text.insert(end, ']');
            text.insert(start, '[');
        }
    }
    text
}

#[test]
fn enter_in_a_paragraph_or_heading_starts_a_new_block() {
    assert_eq!(press_enter("one|\n\ntwo", Within::Text), "one\n\n|\n\ntwo");
    assert_eq!(press_enter("## Ti|tle", Within::Text), "## Ti\n\n|tle");
}

#[test]
fn enter_at_the_end_of_an_inner_line_splits_the_paragraph_there() {
    let source = "first|\nsecond";
    let caret = source.find('|').unwrap();
    let plain = source.replacen('|', "", 1);
    let rewrite = enter(&plain, caret, Within::Text, plain.len());
    assert_eq!(apply(&plain, rewrite), "first\n\n|second");
}

#[test]
fn enter_in_a_list_item_continues_the_list() {
    assert_eq!(press_enter("- one|", Within::Text), "- one\n- |");
    assert_eq!(press_enter("  * one|", Within::Text), "  * one\n  * |");
    assert_eq!(press_enter("9. nine|", Within::Text), "9. nine\n10. |");
    assert_eq!(press_enter("1) a|b", Within::Text), "1) a\n2) |b");
    assert_eq!(
        press_enter("- [x] done|", Within::Text),
        "- [x] done\n- [ ] |"
    );
    assert_eq!(
        press_enter("> - quoted|", Within::Text),
        "> - quoted\n> - |"
    );
}

#[test]
fn enter_before_an_items_text_opens_an_empty_item_above_it() {
    assert_eq!(press_enter("|- item", Within::Text), "- \n- |item");
}

#[test]
fn enter_on_an_empty_item_ends_the_list() {
    assert_eq!(press_enter("- one\n- |", Within::Text), "- one\n|");
    assert_eq!(press_enter("- [ ] |", Within::Text), "|");
    assert_eq!(press_enter("> - |", Within::Text), "> |");
}

#[test]
fn enter_in_a_quote_continues_it_and_an_empty_quote_line_ends_it() {
    assert_eq!(press_enter("> said|", Within::Text), "> said\n\n> |");
    assert_eq!(press_enter("> said\n\n> |", Within::Text), "> said\n\n|");
}

#[test]
fn enter_in_code_is_a_line_break_and_in_a_table_a_new_row() {
    assert_eq!(
        press_enter("```\nfn x() {}|\n```", Within::Code),
        "```\nfn x() {}\n|\n```"
    );
    let table = "| a |\n|---|\n| 1 |";
    let rewrite = enter(table, table.len(), Within::Table, table.len());
    assert_eq!(rewrite.range, table.len()..table.len());
    assert_eq!(rewrite.text, "\n| ");
}

#[test]
fn bold_and_italic_wrap_the_selection_and_come_off_again() {
    let wrap =
        |source: &str, range: Range<usize>, mark: &str| apply(source, toggle(source, range, mark));
    assert_eq!(wrap("make bold now", 5..9, "**"), "make **[bold]** now");
    assert_eq!(wrap("make **bold** now", 7..11, "**"), "make [bold] now");
    assert_eq!(wrap("make **bold** now", 5..13, "**"), "make [bold] now");
    assert_eq!(wrap("make *it* now", 6..8, "*"), "make [it] now");
    assert_eq!(
        wrap("make **it** now", 7..9, "*"),
        "make ***[it]*** now",
        "粗体里再加斜体"
    );
    assert_eq!(
        wrap("make ***it*** now", 8..10, "*"),
        "make **[it]** now",
        "粗斜体去掉斜体还是粗体"
    );
    assert_eq!(wrap("make *it* now", 6..8, "**"), "make ***[it]*** now");
}

#[test]
fn bold_without_a_selection_puts_a_pair_around_the_caret_and_takes_an_empty_pair_away() {
    let toggled = |source: &str, at: usize, mark: &str| apply(source, toggle(source, at..at, mark));
    assert_eq!(toggled("ab", 1, "**"), "a**|**b");
    assert_eq!(toggled("a****b", 3, "**"), "a|b");
    assert_eq!(toggled("a**b", 2, "*"), "a|b", "夹在一对空的斜体符号中间");
}
