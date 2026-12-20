//! 面板文本构造：主程序与文件选择器共用。

/// 把文字切成全角 / 非全角交替的段（字节范围，是不是全角）。等宽排版（文本预览、Markdown
/// 代码）里全角文字（汉字、假名、谚文、全角标点）要换界面无衬线字体：等宽字体自带的 CJK
/// 字形常按「两格」排，一格 0.6 em 时一个汉字占 1.2 em，字间空隙明显过大。
pub(crate) fn wide_script_runs(content: &str) -> Vec<(std::ops::Range<usize>, bool)> {
    let mut runs = Vec::new();
    let mut run_start = 0;
    let mut run_is_wide = None;
    for (index, character) in content.char_indices() {
        let is_wide = is_wide_script(character);
        if run_is_wide.is_some_and(|wide| wide != is_wide) {
            runs.push((run_start..index, run_is_wide == Some(true)));
            run_start = index;
        }
        run_is_wide = Some(is_wide);
    }
    runs.push((run_start..content.len(), run_is_wide == Some(true)));
    runs
}

fn is_wide_script(character: char) -> bool {
    matches!(
        character,
        '\u{1100}'..='\u{11ff}'   // 谚文字母
            | '\u{2e80}'..='\u{2fdf}' // 部首
            | '\u{3000}'..='\u{30ff}' // 全角标点、假名
            | '\u{3100}'..='\u{31ff}' // 注音、谚文兼容、假名扩展
            | '\u{3400}'..='\u{4dbf}' // 汉字扩展 A
            | '\u{4e00}'..='\u{9fff}' // 汉字
            | '\u{a960}'..='\u{a97f}'
            | '\u{ac00}'..='\u{d7ff}' // 谚文音节
            | '\u{f900}'..='\u{faff}' // 兼容汉字
            | '\u{fe30}'..='\u{fe4f}' // 竖排标点
            | '\u{ff00}'..='\u{ffef}' // 全角/半角形式
            | '\u{20000}'..='\u{3134f}' // 汉字扩展 B–G
    )
}

#[cfg(test)]
mod tests {

}
