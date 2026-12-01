use super::*;

fn parse(text: &str) -> DelimitedTable {
    DelimitedTable::parse(text, true)
}

fn strings(cells: &[&str]) -> Vec<String> {
    cells.iter().map(|cell| (*cell).to_owned()).collect()
}

#[test]
fn the_first_record_is_the_header() {
    let table = parse("name,size\nreport.pdf,12\nnotes.txt,3\n");
    assert_eq!(table.columns, strings(&["name", "size"]));
    assert_eq!(
        table.rows,
        vec![strings(&["report.pdf", "12"]), strings(&["notes.txt", "3"])]
    );
    assert!(!table.truncated);
}

#[test]
fn the_delimiter_is_the_one_that_cuts_every_record_the_same_way() {
    for (text, columns) in [
        ("a;b;c\n1;2;3\n", strings(&["a", "b", "c"])),
        ("a\tb\n1\t2\n", strings(&["a", "b"])),
        ("a|b\n1|2\n", strings(&["a", "b"])),
        // 逗号在小数里：分号才是分隔符。
        ("price;qty\n1,5;2\n2,25;4\n", strings(&["price", "qty"])),
    ] {
        assert_eq!(parse(text).columns, columns, "{text:?}");
    }
}

#[test]
fn a_file_with_no_delimiter_is_one_column_of_commas() {
    let table = parse("hello\nworld\n");
    assert_eq!(table.columns, strings(&["hello"]));
    assert_eq!(table.rows, vec![strings(&["world"])]);
}

#[test]
fn quotes_keep_delimiters_and_line_breaks_inside_one_cell() {
    let table = parse("title,note\n\"a, b\",\"two\nlines\"\n\"say \"\"hi\"\"\",x\n");
    assert_eq!(
        table.rows,
        vec![
            strings(&["a, b", "two\nlines"]),
            strings(&["say \"hi\"", "x"])
        ]
    );
}

#[test]
fn short_records_are_padded_so_the_columns_line_up() {
    let table = parse("a,b,c\n1\n1,2,3,4\n");
    assert_eq!(table.columns, strings(&["a", "b", "c", ""]));
    assert_eq!(table.rows[0], strings(&["1", "", "", ""]));
    assert_eq!(table.rows[1], strings(&["1", "2", "3", "4"]));
}

#[test]
fn an_empty_file_is_an_empty_table() {
    let table = parse("");
    assert!(table.columns.is_empty());
    assert!(table.rows.is_empty());
    assert!(!table.truncated);
}

#[test]
fn only_the_first_rows_are_kept_and_the_table_says_so() {
    let mut text = String::from("n,square\n");
    for n in 0..TABLE_ROW_LIMIT + 50 {
        text.push_str(&format!("{n},{}\n", n * n));
    }
    let table = parse(&text);
    assert_eq!(table.rows.len(), TABLE_ROW_LIMIT);
    assert_eq!(
        table.rows[TABLE_ROW_LIMIT - 1][0],
        (TABLE_ROW_LIMIT - 1).to_string()
    );
    assert!(table.truncated);

    let exactly = parse(
        &text
            .lines()
            .take(TABLE_ROW_LIMIT + 1)
            .collect::<Vec<_>>()
            .join("\n"),
    );
    assert_eq!(exactly.rows.len(), TABLE_ROW_LIMIT);
    assert!(!exactly.truncated);
}

#[test]
fn a_head_cut_in_the_middle_drops_the_half_record() {
    let table = DelimitedTable::parse("a,b\n1,2\n3,", false);
    assert_eq!(table.rows, vec![strings(&["1", "2"])]);
    assert!(table.truncated);
}
