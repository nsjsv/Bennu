use super::*;

fn parse(text: &str) -> DelimitedTable {
    DelimitedTable::parse(text, true)
}

/// 第 `row` 行的各格，第 0 行是表头。
fn cells(table: &DelimitedTable, row: usize) -> Vec<&str> {
    table.records.row(row).collect()
}

#[test]
fn the_first_record_is_the_header() {
    let table = parse("name,size\nreport.pdf,12\nnotes.txt,3\n");
    assert_eq!(cells(&table, 0), ["name", "size"]);
    assert_eq!(cells(&table, 1), ["report.pdf", "12"]);
    assert_eq!(cells(&table, 2), ["notes.txt", "3"]);
    assert_eq!(table.records.len(), 2);
    assert!(!table.truncated);
}

#[test]
fn the_delimiter_is_the_one_that_cuts_every_record_the_same_way() {
    for (text, columns) in [
        ("a;b;c\n1;2;3\n", vec!["a", "b", "c"]),
        ("a\tb\n1\t2\n", vec!["a", "b"]),
        ("a|b\n1|2\n", vec!["a", "b"]),
        // 逗号在小数里：分号才是分隔符。
        ("price;qty\n1,5;2\n2,25;4\n", vec!["price", "qty"]),
    ] {
        assert_eq!(cells(&parse(text), 0), columns, "{text:?}");
    }
}

#[test]
fn a_file_with_no_delimiter_is_one_column_of_commas() {
    let table = parse("hello\nworld\n");
    assert_eq!(cells(&table, 0), ["hello"]);
    assert_eq!(cells(&table, 1), ["world"]);
}

#[test]
fn quotes_keep_delimiters_and_line_breaks_inside_one_cell() {
    let table = parse("title,note\n\"a, b\",\"two\nlines\"\n\"say \"\"hi\"\"\",x\n");
    assert_eq!(cells(&table, 1), ["a, b", "two lines"]);
    assert_eq!(cells(&table, 2), ["say \"hi\"", "x"]);
}

/// 头 1 MiB 里可以有一条几十万个逗号的记录：别的记录不能都补成那么宽，几百行就是几个 GB。
#[test]
fn one_very_wide_record_does_not_widen_the_others() {
    let table = parse(&format!("a,b\n{}\n1,2\n3,4\n", ",".repeat(500_000)));
    assert_eq!(cells(&table, 1).len(), 500_001);
    assert_eq!(cells(&table, 3), ["3", "4"]);
}

#[test]
fn an_empty_file_is_an_empty_table() {
    let table = parse("");
    assert!(table.records.is_empty());
    assert!(!table.truncated);
}

#[test]
fn only_the_first_rows_are_kept_and_the_table_says_so() {
    let mut text = String::from("n,square\n");
    for n in 0..TABLE_ROW_LIMIT + 50 {
        text.push_str(&format!("{n},{}\n", n * n));
    }
    let table = parse(&text);
    assert_eq!(table.records.len(), TABLE_ROW_LIMIT);
    let last = (TABLE_ROW_LIMIT - 1).to_string();
    assert_eq!(cells(&table, TABLE_ROW_LIMIT)[0], last);
    assert!(table.truncated);

    let exactly = parse(
        &text
            .lines()
            .take(TABLE_ROW_LIMIT + 1)
            .collect::<Vec<_>>()
            .join("\n"),
    );
    assert_eq!(exactly.records.len(), TABLE_ROW_LIMIT);
    assert!(!exactly.truncated);
}

#[test]
fn a_head_cut_in_the_middle_drops_the_half_record() {
    let table = DelimitedTable::parse("a,b\n1,2\n3,", false);
    assert_eq!(table.records.len(), 1);
    assert_eq!(cells(&table, 1), ["1", "2"]);
    assert!(table.truncated);
}
