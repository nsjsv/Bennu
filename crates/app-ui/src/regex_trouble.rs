//! 编不过的正则错在哪儿、错在什么。

use bennu_localization::{current_language, UiLanguage};
use regex_syntax::ast::ErrorKind;
use regex_syntax::Error;

/// `pattern` 刚才没编过。
pub(crate) fn regex_trouble(pattern: &str) -> String {
    regex_trouble_in(pattern, current_language())
}

fn regex_trouble_in(pattern: &str, language: UiLanguage) -> String {
    let (start, trouble) = match regex_syntax::parse(pattern) {
        Err(Error::Parse(error)) => (error.span().start, syntax_trouble(error.kind(), language)),
        Err(Error::Translate(error)) => (error.span().start, unknown_class(language)),
        // 写法没错：重复的次数套着乘起来，编出来超过了上限。
        _ => return tr_in!(language, "it repeats too many times"),
    };
    tr_in!(language, "character %1, %2", start.column, trouble)
}

fn unknown_class(language: UiLanguage) -> String {
    tr_in!(language, "there is no such kind of character")
}

fn syntax_trouble(kind: &ErrorKind, language: UiLanguage) -> String {
    match kind {
        ErrorKind::GroupUnclosed => tr_in!(language, "this ( has no matching )"),
        ErrorKind::GroupUnopened => tr_in!(language, "this ) has no matching ("),
        ErrorKind::ClassUnclosed => tr_in!(language, "this [ has no matching ]"),
        ErrorKind::ClassRangeInvalid | ErrorKind::ClassRangeLiteral => {
            tr_in!(language, "this range inside [ ] is not valid")
        }
        ErrorKind::RepetitionMissing => tr_in!(language, "there is nothing before it to repeat"),
        ErrorKind::RepetitionCountInvalid
        | ErrorKind::RepetitionCountDecimalEmpty
        | ErrorKind::RepetitionCountUnclosed
        | ErrorKind::DecimalEmpty
        | ErrorKind::DecimalInvalid => tr_in!(language, "the count inside { } is not valid"),
        ErrorKind::EscapeUnexpectedEof => tr_in!(language, "a backslash needs something after it"),
        ErrorKind::EscapeUnrecognized
        | ErrorKind::ClassEscapeInvalid
        | ErrorKind::EscapeHexEmpty
        | ErrorKind::EscapeHexInvalid
        | ErrorKind::EscapeHexInvalidDigit => {
            tr_in!(language, "a backslash does not work with what follows it")
        }
        ErrorKind::UnicodeClassInvalid => unknown_class(language),
        ErrorKind::UnsupportedLookAround => {
            tr_in!(language, "looking ahead or behind is not supported")
        }
        ErrorKind::UnsupportedBackreference => {
            tr_in!(language, "referring back to a group is not supported")
        }
        // 组名、`(?…)` 里的开关这些少见的，说出位置就够找了。
        _ => tr_in!(language, "this cannot be understood"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_broken_pattern_says_where_and_what_is_wrong() {
        for (pattern, said) in [
            ("照片(", "第 3 个字，这个 ( 没有配上 )"),
            ("*.jpg", "第 1 个字，前面没有可以重复的东西"),
            ("[a-", "第 1 个字，这个 [ 没有配上 ]"),
            (r"(a)\1", "第 4 个字，不支持反过来指前面那一组"),
            (r"\p{没有}", "第 1 个字，没有这种字符"),
            ("a{1000}{1000}{1000}", "重复的次数太多了"),
        ] {
            assert!(regex::Regex::new(pattern).is_err(), "{pattern}");
            assert_eq!(regex_trouble_in(pattern, UiLanguage::Chinese), said);
        }
    }
}
