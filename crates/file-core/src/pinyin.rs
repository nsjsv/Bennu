//! 汉字的读音（不分声调）：按首字母分组，打字跳转和搜索用全拼或首字母找名字。简体、繁体都有。

include!(concat!(env!("OUT_DIR"), "/pinyin_readings.rs"));

const FIRST_HAN: u32 = 0x4E00;

/// 一个字的全部读音，空格隔开，常用的在前，「ü」写成 `v`；不是常用区的汉字就是空的。
fn reading_line(character: char) -> &'static str {
    let Some(start) = u32::from(character)
        .checked_sub(FIRST_HAN)
        .and_then(|index| READING_STARTS.get(index as usize))
    else {
        return "";
    };
    let rest = &READINGS[usize::from(*start)..];
    let end = rest.bytes().position(|byte| byte == b'\n');
    &rest[..end.expect("every line of readings ends")]
}

fn readings(character: char) -> std::str::SplitAsciiWhitespace<'static> {
    reading_line(character).split_ascii_whitespace()
}

fn initials(character: char) -> impl Iterator<Item = char> {
    readings(character).filter_map(|reading| reading.chars().next())
}

/// 常用读音的首字母。
pub fn pinyin_initial(character: char) -> Option<char> {
    initials(character).next()
}

/// 名字里能照拼音读成所打字母的一段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpelledRun {
    /// 从哪个字节起、多少个字节。
    pub start: usize,
    pub length: usize,
    /// 最后一个字的音打全了；只打首字母的都算打全。
    pub complete: bool,
}

/// `name` 开头的几个字能不能读成 `typed`（小写）：每个汉字都打全拼，或者都只打首字母，两种不混着，
/// 不然两三个字母什么都对得上。全拼的最后一个字可以没打完（`xiaz` 是「下载」）；别的字照原样比，
/// 中间的空白跳过。一个汉字都没用上的不算，那是字面上对上。
pub fn spelled_at_start(name: &str, typed: &str) -> Option<SpelledRun> {
    initials_at_start(name, typed).or_else(|| syllables_at_start(name, typed, false))
}

/// `name` 里每一处能读成 `typed` 的地方。
pub fn spelled_runs<'a>(name: &'a str, typed: &'a str) -> impl Iterator<Item = SpelledRun> + 'a {
    // 搜一次要比几十万个名字，绝大多数地方头一个字母就对不上。
    let first = typed.chars().next();
    name.char_indices()
        .filter(move |(_, character)| first.is_some_and(|first| can_start(*character, first)))
        .filter_map(move |(start, _)| {
            spelled_at_start(&name[start..], typed).map(|run| SpelledRun { start, ..run })
        })
}

fn can_start(character: char, first: char) -> bool {
    match reading_line(character) {
        "" => is_letter(character, first),
        line => line
            .split_ascii_whitespace()
            .any(|reading| reading.starts_with(first)),
    }
}

fn initials_at_start(name: &str, typed: &str) -> Option<SpelledRun> {
    let mut letters = typed.chars();
    let mut wanted = letters.next()?;
    let mut read_han = false;
    for (at, character) in name.char_indices() {
        if character.is_whitespace() {
            continue;
        }
        let mut initials = initials(character).peekable();
        if initials.peek().is_some() {
            if !initials.any(|initial| initial == wanted) {
                return None;
            }
            read_han = true;
        } else if !is_letter(character, wanted) {
            return None;
        }
        match letters.next() {
            Some(next) => wanted = next,
            None => {
                return read_han.then_some(SpelledRun {
                    start: 0,
                    length: at + character.len_utf8(),
                    complete: true,
                })
            }
        }
    }
    None
}

fn syllables_at_start(name: &str, typed: &str, read_han: bool) -> Option<SpelledRun> {
    let (at, character) = name
        .char_indices()
        .find(|(_, character)| !character.is_whitespace())?;
    let after = at + character.len_utf8();
    let ends_here = |complete| SpelledRun {
        start: 0,
        length: after,
        complete,
    };
    let goes_on = |left: &str, read_han| {
        syllables_at_start(&name[after..], left, read_han).map(|run| SpelledRun {
            length: after + run.length,
            ..run
        })
    };
    let mut readings = readings(character).peekable();
    if readings.peek().is_none() {
        let mut letters = typed.chars();
        if !is_letter(character, letters.next()?) {
            return None;
        }
        return match letters.as_str() {
            "" => read_han.then(|| ends_here(true)),
            left => goes_on(left, read_han),
        };
    }
    readings
        .filter_map(|reading| match typed_syllable(reading, typed) {
            TypedSyllable::Whole("") => Some(ends_here(true)),
            TypedSyllable::Whole(left) => goes_on(left, true),
            TypedSyllable::Unfinished => Some(ends_here(false)),
            TypedSyllable::Different => None,
        })
        .max_by_key(|run| run.complete)
}

enum TypedSyllable<'a> {
    /// 这个音打全了，后面还有这些。
    Whole(&'a str),
    /// 打到这个音的一半就没了。
    Unfinished,
    Different,
}

fn typed_syllable<'a>(reading: &str, typed: &'a str) -> TypedSyllable<'a> {
    // 「女」输入法里打 nv，平常也写 nu。
    let same = reading
        .bytes()
        .zip(typed.bytes())
        .all(|(read, typed)| read == typed || (read == b'v' && typed == b'u'));
    match typed.get(reading.len()..) {
        _ if !same => TypedSyllable::Different,
        Some(left) => TypedSyllable::Whole(left),
        None => TypedSyllable::Unfinished,
    }
}

fn is_letter(character: char, wanted: char) -> bool {
    character == wanted || character.to_lowercase().eq(std::iter::once(wanted))
}

#[cfg(test)]
#[path = "pinyin_tests.rs"]
mod tests;
