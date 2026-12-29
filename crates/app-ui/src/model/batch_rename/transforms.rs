use file_core::{entry_stem, EntryNameKind};
use regex::Regex;

use super::{
    BatchRenameCaseRule, BatchRenameExtensionMode, BatchRenameInsertMode, BatchRenameRandomMode,
    BatchRenameRemoveClass, BatchRenameRemoveMode, BatchRenameReplaceScope, BatchRenameRule,
    BatchRenameRuleParams, BatchRenameSequenceRule, BatchRenameSliceMode, BatchRenameSource,
    BatchRenameTemplateToken,
};
use crate::regex_trouble::regex_trouble;

/// 每轮预览只做一次的准备工作：正则编译与列表名单解析按规则 id 缓存。
pub(super) struct PreparedBatchRenameRules {
    /// 写错了的不在里面，写在 `troubles` 里。
    regexes: Vec<(u64, Regex)>,
    troubles: Vec<(u64, String)>,
    list_names: Vec<(u64, Vec<String>)>,
}

impl PreparedBatchRenameRules {
    pub(super) fn new(rules: &[BatchRenameRule]) -> Self {
        let mut regexes = Vec::new();
        let mut troubles = Vec::new();
        let mut list_names = Vec::new();
        for rule in rules {
            match &rule.params {
                BatchRenameRuleParams::Regex(params) => match Regex::new(&params.pattern) {
                    Ok(regex) => regexes.push((rule.id, regex)),
                    Err(_) => troubles.push((rule.id, regex_trouble(&params.pattern))),
                },
                BatchRenameRuleParams::List(params) => {
                    list_names.push((rule.id, parse_list_names(&params.names)));
                }
                _ => {}
            }
        }
        Self {
            regexes,
            troubles,
            list_names,
        }
    }

    pub(super) fn into_troubles(self) -> Vec<(u64, String)> {
        self.troubles
    }

    fn regex_for(&self, id: u64) -> Option<&Regex> {
        let mut regexes = self.regexes.iter();
        let found = regexes.find(|(rule_id, _)| *rule_id == id);
        found.map(|(_, regex)| regex)
    }

    fn list_for(&self, id: u64) -> &[String] {
        let mut lists = self.list_names.iter();
        let found = lists.find(|(rule_id, _)| *rule_id == id);
        &found.expect("每条名单规则都拆过").1
    }
}

/// 规则管道求值：按用户排列的顺序逐条应用，每条规则以上一条的输出为输入。
/// 有一条规则写错了就没有。
pub(super) fn rename_with_rules(
    prepared: &PreparedBatchRenameRules,
    rules: &[BatchRenameRule],
    item: &BatchRenameSource,
    preview_index: usize,
) -> Option<String> {
    let mut name = item.name.clone();
    for rule in rules.iter().filter(|rule| rule.enabled) {
        name = apply_rule(prepared, rule.id, &rule.params, name, item, preview_index)?;
    }
    Some(name)
}

fn apply_rule(
    prepared: &PreparedBatchRenameRules,
    rule_id: u64,
    params: &BatchRenameRuleParams,
    name: String,
    item: &BatchRenameSource,
    preview_index: usize,
) -> Option<String> {
    let with_stem = |change: &dyn Fn(&str) -> String| {
        let (stem, extension) = split_file_name(&name, item.kind);
        join_stem_extension(change(stem), extension)
    };
    Some(match params {
        BatchRenameRuleParams::Template(params) => {
            let random_text = deterministic_random_text(
                &item.name,
                preview_index,
                6,
                "abcdefghijklmnopqrstuvwxyz0123456789",
            );
            render_template(
                &canonical_template(&params.template),
                &name,
                item,
                preview_index.saturating_add(1),
                &random_text,
            )
        }
        BatchRenameRuleParams::Replace(params) if params.find.is_empty() => name,
        BatchRenameRuleParams::Replace(params) => with_stem(&|stem| {
            replace_text(
                stem,
                &params.find,
                &params.replacement,
                params.scope,
                parse_optional_usize(&params.range_start_input),
                parse_optional_usize(&params.range_length_input),
                params.ignore_case,
            )
        }),
        BatchRenameRuleParams::Insert(params) => {
            let position = parse_usize_or_default(&params.position_input, 0);
            match params.ignore_extension {
                true => with_stem(&|stem| insert_text(stem, params, position)),
                false => insert_text(&name, params, position),
            }
        }
        BatchRenameRuleParams::Slice(params) => {
            let start = parse_optional_usize(&params.start_input);
            let length = parse_optional_usize(&params.length_input);
            if start.is_none() && length.is_none() {
                return Some(name);
            }
            with_stem(&|stem| slice_text(stem, params, start.unwrap_or(0), length))
        }
        BatchRenameRuleParams::Remove(params) => {
            let start = parse_usize_or_default(&params.start_input, 0);
            let length = parse_optional_usize(&params.length_input);
            with_stem(&|stem| remove_text(stem, params, start, length))
        }
        BatchRenameRuleParams::Case(case) => with_stem(&|stem| apply_case_rule(stem, *case)),
        BatchRenameRuleParams::Random(params) => {
            let random_text = deterministic_random_text(
                &item.name,
                preview_index,
                parse_usize_or_default(&params.length_input, 6).min(64),
                &params.alphabet,
            );
            with_stem(&|stem| apply_random_rule(stem, &random_text, params.mode))
        }
        BatchRenameRuleParams::Sequence(params) => {
            let (stem, extension) = split_file_name(&name, item.kind);
            let mut numbered = params.numbered(preview_index);
            if params.include_original_stem && !stem.is_empty() {
                numbered.push(' ');
                numbered.push_str(stem);
            }
            join_stem_extension(numbered, extension.filter(|_| params.preserve_extension))
        }
        // 文件夹没有扩展名，也不给它添一个。
        BatchRenameRuleParams::Extension(_) if item.kind == EntryNameKind::Directory => name,
        BatchRenameRuleParams::Extension(params) => {
            let (stem, extension) = split_file_name(&name, item.kind);
            let changed = apply_extension_rule(extension, params);
            join_stem_extension(stem.to_owned(), changed.as_deref())
        }
        BatchRenameRuleParams::Regex(params) if params.pattern.is_empty() => name,
        BatchRenameRuleParams::Regex(params) => prepared
            .regex_for(rule_id)?
            .replace_all(&name, params.replacement.as_str())
            .into_owned(),
        BatchRenameRuleParams::List(params) if params.names.trim().is_empty() => name,
        BatchRenameRuleParams::List(_) => {
            let names = prepared.list_for(rule_id);
            names.get(preview_index).cloned().unwrap_or(name)
        }
    })
}

impl BatchRenameSequenceRule {
    /// 第 `index` 个编成什么：前缀和补了零的数。补到比任何名字都长就够了。
    pub(crate) fn numbered(&self, index: usize) -> String {
        let start = parse_usize_or_default(&self.start_input, 1);
        let step = parse_usize_or_default(&self.step_input, 1);
        let digits = parse_usize_or_default(&self.padding_input, 0).min(255);
        let number = start.saturating_add(index.saturating_mul(step));
        format!("{}{number:0digits$}", self.prefix)
    }
}

fn replace_text(
    source: &str,
    find: &str,
    replacement: &str,
    scope: BatchRenameReplaceScope,
    range_start: Option<usize>,
    range_length: Option<usize>,
    ignore_case: bool,
) -> String {
    match scope {
        BatchRenameReplaceScope::All => replace_all(source, find, replacement, ignore_case),
        BatchRenameReplaceScope::First => {
            replace_first_match(source, find, replacement, ignore_case)
                .unwrap_or_else(|| source.to_owned())
        }
        BatchRenameReplaceScope::Last => replace_last_match(source, find, replacement, ignore_case)
            .unwrap_or_else(|| source.to_owned()),
        BatchRenameReplaceScope::Range => replace_in_range(
            source,
            find,
            replacement,
            range_start.unwrap_or(0),
            range_length,
            ignore_case,
        ),
    }
}

fn insert_text(source: &str, params: &super::BatchRenameInsertRule, position: usize) -> String {
    match params.mode {
        BatchRenameInsertMode::Before => format!("{}{}", params.text, source),
        BatchRenameInsertMode::After => format!("{}{}", source, params.text),
        BatchRenameInsertMode::Position => {
            insert_text_at_char_position(source, &params.text, position)
        }
        BatchRenameInsertMode::AfterAnchor => {
            insert_text_after_anchor(source, &params.anchor, &params.text)
        }
    }
}

fn slice_text(
    source: &str,
    params: &super::BatchRenameSliceRule,
    start: usize,
    length: Option<usize>,
) -> String {
    match params.mode {
        BatchRenameSliceMode::Position => slice_text_by_chars(source, start, length),
        BatchRenameSliceMode::AfterAnchor => {
            slice_text_after_anchor(source, &params.anchor, length)
        }
    }
}

fn remove_text(
    source: &str,
    params: &super::BatchRenameRemoveRule,
    start: usize,
    length: Option<usize>,
) -> String {
    match params.mode {
        BatchRenameRemoveMode::TextAndRange => {
            let mut next = source.to_owned();
            if !params.text.is_empty() {
                next = next.replace(&params.text, "");
            }
            if !params.start_input.trim().is_empty() || !params.length_input.trim().is_empty() {
                next = remove_text_by_char_range(&next, start, length);
            }
            next
        }
        BatchRenameRemoveMode::CharacterClasses => remove_char_classes(source, &params.classes),
    }
}

fn apply_extension_rule(
    extension: Option<&str>,
    params: &super::BatchRenameExtensionRule,
) -> Option<String> {
    match params.mode {
        BatchRenameExtensionMode::Preserve => extension.map(str::to_owned),
        BatchRenameExtensionMode::Remove => None,
        BatchRenameExtensionMode::Replace => normalize_extension(&params.replacement),
        BatchRenameExtensionMode::Lowercase => extension.map(str::to_lowercase),
        BatchRenameExtensionMode::Uppercase => extension.map(str::to_uppercase),
    }
}

fn apply_random_rule(stem: &str, random_text: &str, mode: BatchRenameRandomMode) -> String {
    match mode {
        BatchRenameRandomMode::Off => stem.to_owned(),
        BatchRenameRandomMode::ReplaceStem => random_text.to_owned(),
        BatchRenameRandomMode::Prefix => format!("{random_text}{stem}"),
        BatchRenameRandomMode::Suffix => format!("{stem}{random_text}"),
    }
}

fn canonical_template(template: &str) -> String {
    let mut canonical = template.to_owned();
    for token in BatchRenameTemplateToken::ALL {
        for label in token.localized_labels() {
            canonical = canonical.replace(&label, token.engine_token());
        }
    }
    canonical
}

fn render_template(
    template: &str,
    current_name: &str,
    item: &BatchRenameSource,
    number: usize,
    random_text: &str,
) -> String {
    let current = split_file_name(current_name, item.kind);
    let original = split_file_name(&item.name, item.kind);
    fill_name_template(template, |token| {
        Some(match token {
            "name" => current_name.to_owned(),
            "stem" => current.0.to_owned(),
            "ext" => current.1.unwrap_or_default().to_owned(),
            "index" | "n" => number.to_string(),
            "n2" => format!("{number:02}"),
            "n3" => format!("{number:03}"),
            "original" => item.name.clone(),
            "original_stem" => original.0.to_owned(),
            "original_ext" => original.1.unwrap_or_default().to_owned(),
            "random" => random_text.to_owned(),
            _ => return None,
        })
    })
}

/// 名字的模板里 `{变量}` 换成 `value` 给的字，不认得的原样留着。换上去的字不再当模板看：名字里本来就能有 `{n}`。
/// 没有扩展名的，写在扩展名前面的那个点一起去掉。
pub(crate) fn fill_name_template(template: &str, value: impl Fn(&str) -> Option<String>) -> String {
    let mut name = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        name.push_str(&rest[..start]);
        rest = &rest[start..];
        let filled = rest
            .find('}')
            .and_then(|end| Some((&rest[1..end], value(&rest[1..end])?)));
        let Some((token, text)) = filled else {
            name.push('{');
            rest = &rest[1..];
            continue;
        };
        if text.is_empty() && token.ends_with("ext") && name.ends_with('.') {
            name.pop();
        }
        name.push_str(&text);
        rest = &rest[token.len() + 2..];
    }
    name.push_str(rest);
    name
}

fn parse_list_names(input: &str) -> Vec<String> {
    if input.trim().is_empty() {
        return Vec::new();
    }

    let names = if input.contains('\n') {
        input.lines().collect::<Vec<_>>()
    } else {
        input.split('|').collect::<Vec<_>>()
    };
    names
        .into_iter()
        .map(|name| name.trim_matches('\r').trim().to_owned())
        .collect()
}

fn normalize_extension(input: &str) -> Option<String> {
    let extension = input.trim().trim_start_matches('.');
    if extension.is_empty() || extension.eq_ignore_ascii_case("remove") {
        None
    } else {
        Some(extension.to_owned())
    }
}

/// 主名和扩展名（不带点），和单个改名、起不重名的名字同一条拆法。
pub(crate) fn split_file_name(name: &str, kind: EntryNameKind) -> (&str, Option<&str>) {
    let stem = entry_stem(name, kind);
    (stem, name[stem.len()..].strip_prefix('.'))
}

fn join_stem_extension(mut stem: String, extension: Option<&str>) -> String {
    if let Some(extension) = extension {
        stem.push('.');
        stem.push_str(extension);
    }
    stem
}

fn insert_text_at_char_position(source: &str, text: &str, position: usize) -> String {
    let byte_position = source
        .char_indices()
        .map(|(index, _)| index)
        .chain(std::iter::once(source.len()))
        .nth(position)
        .unwrap_or(source.len());
    let mut next = String::with_capacity(source.len() + text.len());
    next.push_str(&source[..byte_position]);
    next.push_str(text);
    next.push_str(&source[byte_position..]);
    next
}

fn insert_text_after_anchor(source: &str, anchor: &str, text: &str) -> String {
    if anchor.is_empty() {
        return format!("{source}{text}");
    }
    let Some(byte_position) = source.find(anchor).map(|index| index + anchor.len()) else {
        return format!("{source}{text}");
    };
    let mut next = String::with_capacity(source.len() + text.len());
    next.push_str(&source[..byte_position]);
    next.push_str(text);
    next.push_str(&source[byte_position..]);
    next
}

fn slice_text_by_chars(source: &str, start: usize, length: Option<usize>) -> String {
    let chars = source.chars().collect::<Vec<_>>();
    if start >= chars.len() {
        return String::new();
    }
    let end = length
        .map(|length| start.saturating_add(length).min(chars.len()))
        .unwrap_or(chars.len());
    chars[start..end].iter().collect()
}

fn slice_text_after_anchor(source: &str, anchor: &str, length: Option<usize>) -> String {
    if anchor.is_empty() {
        return String::new();
    }
    let Some(start) = source
        .find(anchor)
        .map(|index| source[..index + anchor.len()].chars().count())
    else {
        return String::new();
    };
    slice_text_by_chars(source, start, length)
}

fn remove_text_by_char_range(source: &str, start: usize, length: Option<usize>) -> String {
    let chars = source.chars().collect::<Vec<_>>();
    if start >= chars.len() {
        return source.to_owned();
    }
    let end = length
        .map(|length| start.saturating_add(length).min(chars.len()))
        .unwrap_or(chars.len());
    chars
        .iter()
        .enumerate()
        .filter_map(|(index, character)| {
            if (start..end).contains(&index) {
                None
            } else {
                Some(*character)
            }
        })
        .collect()
}

fn remove_char_classes(source: &str, classes: &[BatchRenameRemoveClass]) -> String {
    source
        .chars()
        .filter(|character| {
            !classes
                .iter()
                .any(|class| remove_class_matches(*class, *character))
        })
        .collect()
}

fn remove_class_matches(class: BatchRenameRemoveClass, character: char) -> bool {
    match class {
        BatchRenameRemoveClass::Lowercase => character.is_lowercase(),
        BatchRenameRemoveClass::Uppercase => character.is_uppercase(),
        BatchRenameRemoveClass::Digits => character.is_ascii_digit(),
        BatchRenameRemoveClass::Symbols => {
            !character.is_alphanumeric() && !character.is_whitespace() && !is_bracket(character)
        }
        BatchRenameRemoveClass::Brackets => is_bracket(character),
        BatchRenameRemoveClass::Whitespace => character.is_whitespace(),
        BatchRenameRemoveClass::Hanzi => is_hanzi(character),
    }
}

fn is_bracket(character: char) -> bool {
    matches!(character, '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>')
}

fn is_hanzi(character: char) -> bool {
    matches!(character as u32,
        0x3400..=0x4DBF |
        0x4E00..=0x9FFF |
        0xF900..=0xFAFF |
        0x20000..=0x2A6DF |
        0x2A700..=0x2B73F |
        0x2B740..=0x2B81F |
        0x2B820..=0x2CEAF |
        0x2CEB0..=0x2EBEF |
        0x30000..=0x3134F)
}

fn replace_all(source: &str, find: &str, replacement: &str, ignore_case: bool) -> String {
    if !ignore_case {
        return source.replace(find, replacement);
    }
    replace_all_case_insensitive(source, find, replacement)
}

fn replace_all_case_insensitive(source: &str, find: &str, replacement: &str) -> String {
    let mut next = String::new();
    let mut remainder = source;
    while let Some((start, end)) = find_case_insensitive(remainder, find) {
        next.push_str(&remainder[..start]);
        next.push_str(replacement);
        remainder = &remainder[end..];
    }
    next.push_str(remainder);
    next
}

fn replace_first_match(
    source: &str,
    find: &str,
    replacement: &str,
    ignore_case: bool,
) -> Option<String> {
    let (start, end) = if ignore_case {
        find_case_insensitive(source, find)?
    } else {
        let start = source.find(find)?;
        (start, start + find.len())
    };
    Some(replace_byte_range(source, start, end, replacement))
}

fn replace_last_match(
    source: &str,
    find: &str,
    replacement: &str,
    ignore_case: bool,
) -> Option<String> {
    let (start, end) = if ignore_case {
        find_last_case_insensitive(source, find)?
    } else {
        let start = source.rfind(find)?;
        (start, start + find.len())
    };
    Some(replace_byte_range(source, start, end, replacement))
}

fn replace_in_range(
    source: &str,
    find: &str,
    replacement: &str,
    start: usize,
    length: Option<usize>,
    ignore_case: bool,
) -> String {
    let chars = source.chars().collect::<Vec<_>>();
    if start >= chars.len() {
        return source.to_owned();
    }
    let end = length
        .map(|value| start.saturating_add(value).min(chars.len()))
        .unwrap_or(chars.len());
    let prefix: String = chars[..start].iter().collect();
    let middle: String = chars[start..end].iter().collect();
    let suffix: String = chars[end..].iter().collect();
    format!(
        "{}{}{}",
        prefix,
        replace_all(&middle, find, replacement, ignore_case),
        suffix
    )
}

fn replace_byte_range(source: &str, start: usize, end: usize, replacement: &str) -> String {
    let mut next = String::with_capacity(source.len() + replacement.len());
    next.push_str(&source[..start]);
    next.push_str(replacement);
    next.push_str(&source[end..]);
    next
}

fn find_case_insensitive(source: &str, needle: &str) -> Option<(usize, usize)> {
    if needle.is_empty() {
        return None;
    }
    for (start, _) in source.char_indices() {
        let end = source[start..]
            .char_indices()
            .nth(needle.chars().count())
            .map(|(offset, _)| start + offset)
            .unwrap_or(source.len());
        if case_insensitive_match(&source[start..end], needle) {
            return Some((start, end));
        }
    }
    None
}

fn find_last_case_insensitive(source: &str, needle: &str) -> Option<(usize, usize)> {
    if needle.is_empty() {
        return None;
    }
    let mut last = None;
    for (start, _) in source.char_indices() {
        let end = source[start..]
            .char_indices()
            .nth(needle.chars().count())
            .map(|(offset, _)| start + offset)
            .unwrap_or(source.len());
        if case_insensitive_match(&source[start..end], needle) {
            last = Some((start, end));
        }
    }
    last
}

fn case_insensitive_match(source: &str, needle: &str) -> bool {
    source
        .chars()
        .flat_map(|character| character.to_lowercase())
        .eq(needle
            .chars()
            .flat_map(|character| character.to_lowercase()))
}

fn apply_case_rule(source: &str, case: BatchRenameCaseRule) -> String {
    match case {
        BatchRenameCaseRule::Unchanged => source.to_owned(),
        BatchRenameCaseRule::Lowercase => source.to_lowercase(),
        BatchRenameCaseRule::Uppercase => source.to_uppercase(),
        BatchRenameCaseRule::TitleCase => title_case(source),
        BatchRenameCaseRule::InvertCase => invert_case(source),
    }
}

fn title_case(source: &str) -> String {
    let mut next_word = true;
    let mut output = String::new();
    for character in source.chars() {
        if character.is_alphanumeric() {
            if next_word {
                output.extend(character.to_uppercase());
                next_word = false;
            } else {
                output.extend(character.to_lowercase());
            }
        } else {
            output.push(character);
            next_word = true;
        }
    }
    output
}

fn invert_case(source: &str) -> String {
    let mut output = String::with_capacity(source.len());
    for character in source.chars() {
        if character.is_lowercase() {
            output.extend(character.to_uppercase());
        } else if character.is_uppercase() {
            output.extend(character.to_lowercase());
        } else {
            output.push(character);
        }
    }
    output
}

fn deterministic_random_text(name: &str, index: usize, length: usize, alphabet: &str) -> String {
    let alphabet = alphabet.chars().collect::<Vec<_>>();
    let alphabet = if alphabet.is_empty() {
        "abcdefghijklmnopqrstuvwxyz0123456789"
            .chars()
            .collect::<Vec<_>>()
    } else {
        alphabet
    };
    let mut hasher = blake3::Hasher::new();
    hasher.update(name.as_bytes());
    hasher.update(&index.to_le_bytes());
    let hash = hasher.finalize();
    let mut seed_bytes = [0u8; 8];
    seed_bytes.copy_from_slice(&hash.as_bytes()[..8]);
    let mut seed = u64::from_le_bytes(seed_bytes);

    let mut output = String::new();
    for _ in 0..length {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let character = alphabet[(seed as usize) % alphabet.len()];
        output.push(character);
    }
    output
}

fn parse_usize_or_default(input: &str, default: usize) -> usize {
    input.trim().parse::<usize>().unwrap_or(default)
}

fn parse_optional_usize(input: &str) -> Option<usize> {
    let input = input.trim();
    if input.is_empty() {
        None
    } else {
        input.parse::<usize>().ok()
    }
}
