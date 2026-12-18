//! 批量重命名框里写的字：规则一行的概要、预览里新名字哪段变了。两个外壳的框写同一份。

use crate::model::{BatchRenameRule, BatchRenameRuleParams};

/// 预览里一个名字最多写几个字，长的从中间省略，变了的那段留着。
pub(crate) const PREVIEW_NAME_MAX_CHARS: usize = 38;

pub(crate) fn rule_summary(rule: &BatchRenameRule) -> String {
    let label = rule.params.kind().label();
    match &rule.params {
        BatchRenameRuleParams::Template(params) => format!("{label}: {}", params.template),
        BatchRenameRuleParams::Replace(params) => {
            format!("{label}: {} → {}", params.find, params.replacement)
        }
        BatchRenameRuleParams::Insert(params) => format!("{label}: {}", params.text),
        BatchRenameRuleParams::Slice(_) => label,
        BatchRenameRuleParams::Remove(params) => format!("{label}: {}", params.text),
        BatchRenameRuleParams::Case(params) => format!("{label}: {}", params.label()),
        BatchRenameRuleParams::Sequence(params) => {
            let padding = params.padding_input.trim().parse::<usize>().unwrap_or(2);
            format!("{label}: {}{:0padding$}+", params.prefix, 1)
        }
        BatchRenameRuleParams::Random(params) => format!("{label}: {}", params.mode.label()),
        BatchRenameRuleParams::Extension(params) => {
            format!("{label}: {}", params.mode.label())
        }
        BatchRenameRuleParams::Regex(params) => format!("{label}: {}", params.pattern),
        BatchRenameRuleParams::List(params) => {
            let lines = params
                .names
                .lines()
                .count()
                .max(if params.names.trim().is_empty() { 0 } else { 1 });
            format!("{label}: {lines}")
        }
    }
}

/// 新名字按和原名一样的开头、结尾切开，中间变了的那段标出来（`true`）；超过 `max_chars` 时收短没变的两头，
/// 变了的那段尽量留着。
pub(crate) fn diff_name_display(
    original: &str,
    target: &str,
    max_chars: usize,
) -> Vec<(String, bool)> {
    if original == target {
        return vec![(target.to_owned(), false)];
    }

    let original_chars: Vec<char> = original.chars().collect();
    let target_chars: Vec<char> = target.chars().collect();
    let prefix = original_chars
        .iter()
        .zip(target_chars.iter())
        .take_while(|(left, right)| left == right)
        .count();
    let max_suffix = (original_chars.len() - prefix).min(target_chars.len() - prefix);
    let mut suffix = 0;
    while suffix < max_suffix
        && original_chars[original_chars.len() - 1 - suffix]
            == target_chars[target_chars.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let middle = target_chars.len() - prefix - suffix;

    let span = |start: usize, end: usize, changed: bool| {
        (target_chars[start..end].iter().collect::<String>(), changed)
    };
    let mut segments = Vec::new();
    if total_chars(prefix, middle, suffix) <= max_chars {
        if prefix > 0 {
            segments.push(span(0, prefix, false));
        }
        if middle > 0 {
            segments.push(span(prefix, prefix + middle, true));
        }
        if suffix > 0 {
            segments.push(span(prefix + middle, target_chars.len(), false));
        }
        return segments;
    }

    // 超长名：收缩未变更的前后缀，尽量保住变更段可见
    let head = prefix.min(max_chars / 3);
    let tail = suffix.min(max_chars / 3);
    let mid_budget = max_chars.saturating_sub(head + tail).saturating_sub(2);
    if mid_budget == 0 {
        return vec![(target_chars.iter().collect::<String>(), false)];
    }

    if head > 0 {
        segments.push(span(0, head, false));
        if prefix > head {
            segments.push(("…".to_owned(), false));
        }
    }
    if middle > 0 {
        if middle > mid_budget {
            let mid_head = mid_budget / 2;
            let mid_tail = mid_budget - mid_head;
            segments.push(span(prefix, prefix + mid_head, true));
            if mid_tail > 0 {
                segments.push(("…".to_owned(), true));
                segments.push(span(prefix + middle - mid_tail, prefix + middle, true));
            }
        } else {
            segments.push(span(prefix, prefix + middle, true));
        }
    }
    if tail > 0 {
        if suffix > tail {
            segments.push(("…".to_owned(), false));
        }
        segments.push(span(target_chars.len() - tail, target_chars.len(), false));
    }

    segments
}

fn total_chars(prefix: usize, middle: usize, suffix: usize) -> usize {
    prefix + middle + suffix
}

#[cfg(test)]
mod tests {
    use super::diff_name_display;

    #[test]
    fn identical_names_render_single_unchanged_segment() {
        let segments = diff_name_display("photo.jpg", "photo.jpg", 38);
        assert_eq!(segments, vec![("photo.jpg".to_owned(), false)]);
    }

    #[test]
    fn changed_middle_is_highlighted() {
        let segments = diff_name_display("photo_old.jpg", "photo_new.jpg", 38);
        assert_eq!(
            segments,
            vec![
                ("photo_".to_owned(), false),
                ("new".to_owned(), true),
                (".jpg".to_owned(), false),
            ]
        );
    }

    #[test]
    fn appended_suffix_is_highlighted() {
        let segments = diff_name_display("file.txt", "file_backup.txt", 38);
        assert_eq!(
            segments,
            vec![
                ("file".to_owned(), false),
                ("_backup".to_owned(), true),
                (".txt".to_owned(), false)
            ]
        );
    }

    #[test]
    fn long_names_keep_highlight_within_budget() {
        let segments = diff_name_display("aaaaaaaaaa_old_end", "aaaaaaaaaa_NEW_end", 12);
        let rendered: String = segments.iter().map(|(text, _)| text.as_str()).collect();
        assert!(rendered.chars().count() <= 12 + 3);
        assert!(segments.iter().any(|(_, changed)| *changed));
    }
}
