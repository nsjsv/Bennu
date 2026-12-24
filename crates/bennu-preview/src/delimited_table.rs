//! CSV/TSV 的表格形态：打开时在后台线程把文件开头一段切成格子，画的时候只借用。
//! 只读开头是故意的：预览是看一眼，读完几百 MB 的导出文件不值得。

use std::cmp::Reverse;

use csv::ReaderBuilder;

/// 表格只读文件开头这么多字节。
pub(crate) const TABLE_HEAD_BYTES: u64 = 1024 * 1024;
/// 表头之外最多显示的行数：每个格子是一个部件，行数直接决定每帧的排版量。
pub(crate) const TABLE_ROW_LIMIT: usize = 500;
/// 猜分隔符时看开头多少条记录。
const DELIMITER_SAMPLE_RECORDS: usize = 20;
/// 文件名和类型库只告诉我们“是 CSV”，实际用哪个分隔符要看内容（欧洲的导出常用分号）。
const CANDIDATE_DELIMITERS: &[u8; 4] = b",;\t|";

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct DelimitedTable {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    /// 文件比读到的多，或者行数到了上限。
    pub truncated: bool,
}

impl DelimitedTable {
    /// `head` 是文件开头解码出的文字；`head_is_whole_file` 为假时它的最后一条记录可能被截断。
    pub(crate) fn parse(head: &str, head_is_whole_file: bool) -> Self {
        let delimiter = sniff_delimiter(head);
        let mut records: Vec<Vec<String>> = reader(head, delimiter)
            .records()
            .take(TABLE_ROW_LIMIT + 2)
            // 记录长短不一已经由 `flexible` 放过；文字是 &str，不会有编码错误。
            .map_while(Result::ok)
            .map(|record| record.iter().map(str::to_owned).collect())
            .collect();
        let more_rows = records.len() > TABLE_ROW_LIMIT + 1;
        records.truncate(TABLE_ROW_LIMIT + 1);
        if !more_rows && !head_is_whole_file {
            records.pop();
        }
        let width = records.iter().map(Vec::len).max().unwrap_or(0);
        for record in &mut records {
            record.resize(width, String::new());
        }
        let columns = if records.is_empty() {
            Vec::new()
        } else {
            records.remove(0)
        };
        Self {
            columns,
            rows: records,
            truncated: more_rows || !head_is_whole_file,
        }
    }
}

fn reader(text: &str, delimiter: u8) -> csv::Reader<&[u8]> {
    ReaderBuilder::new()
        .delimiter(delimiter)
        .has_headers(false)
        .flexible(true)
        .from_reader(text.as_bytes())
}

/// 开头几条记录里，哪个分隔符切出来的列数最整齐（多于一列、且和第一条一样）；并列取靠前的。
fn sniff_delimiter(head: &str) -> u8 {
    let tidy_records = |delimiter: u8| {
        let mut records = reader(head, delimiter)
            .into_records()
            .take(DELIMITER_SAMPLE_RECORDS)
            .map_while(Result::ok);
        let Some(first) = records.next().map(|record| record.len()).filter(|&n| n > 1) else {
            return 0;
        };
        1 + records.filter(|record| record.len() == first).count()
    };
    CANDIDATE_DELIMITERS
        .iter()
        .copied()
        .enumerate()
        .max_by_key(|&(position, delimiter)| (tidy_records(delimiter), Reverse(position)))
        .map_or(b',', |(_, delimiter)| delimiter)
}

#[cfg(test)]
#[path = "delimited_table_tests.rs"]
mod tests;
