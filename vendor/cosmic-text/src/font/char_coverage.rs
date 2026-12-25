// SPDX-License-Identifier: MIT OR Apache-2.0

//! Bennu 补丁：哪个字在哪款字体里，一次读好。
//!
//! 界面字体、各文字和常用的回退都没有的字，要在所有装着的字体里找。挨个打开字体文件查，几百款字体的机器上一个字就要
//! 十几毫秒，一屏名字里全是这种字时要好几秒。fontconfig 的缓存里有每款字体的字符表，几十毫秒全拿来；很多字体（同一家族的
//! 各个字重）字符表一样，只留一份，九百多款一共一百来 KB。真碰到这种字才读。

use std::path::Path;
use std::process::{Command, Stdio};

use skrifa::MetadataProvider as _;

use crate::HashMap;

/// 一段一段的码位，两头都算，从小到大。
type CodepointRanges = Vec<(u32, u32)>;

pub(crate) struct CharCoverage {
    charsets: Vec<CodepointRanges>,
    /// 每 256 个码位里有字的是哪几份：少见的字只有几份有，不用每份都查。
    pages: HashMap<u32, Vec<usize>>,
    /// 每款字体的字符表是 `charsets` 里的第几份。
    faces: HashMap<fontdb::ID, usize>,
}

impl CharCoverage {
    pub(crate) fn read(db: &fontdb::Database) -> Self {
        let listed = db
            .faces()
            .any(|face| face_path(face).is_some())
            .then(list_from_fontconfig)
            .flatten()
            .unwrap_or_default();
        let mut listed_at: HashMap<(&Path, u32), usize> = HashMap::default();
        let mut known: HashMap<&str, usize> = HashMap::default();
        let mut charsets = Vec::new();
        for record in listed.split('\u{1e}') {
            let mut fields = record.split('\u{1f}');
            let (Some(file), Some(Ok(index)), Some(charset)) =
                (fields.next(), fields.next().map(str::parse), fields.next())
            else {
                continue;
            };
            let position = *known.entry(charset).or_insert_with(|| {
                charsets.push(parse_charset(charset));
                charsets.len() - 1
            });
            listed_at.insert((Path::new(file), index), position);
        }
        let faces = db
            .faces()
            .map(|face| {
                let listed = face_path(face).and_then(|path| listed_at.get(&(path, face.index)));
                // 不在 fontconfig 里的（没装 fontconfig、直接给的字体数据）从字体自己的字符表读。
                let position = listed.copied().unwrap_or_else(|| {
                    charsets.push(charset_in_file(db, face.id));
                    charsets.len() - 1
                });
                (face.id, position)
            })
            .collect();
        let mut pages: HashMap<u32, Vec<usize>> = HashMap::default();
        for (position, ranges) in charsets.iter().enumerate() {
            for page in ranges
                .iter()
                .flat_map(|(first, last)| first >> 8..=last >> 8)
            {
                let charsets = pages.entry(page).or_default();
                if charsets.last() != Some(&position) {
                    charsets.push(position);
                }
            }
        }
        Self {
            charsets,
            pages,
            faces,
        }
    }

    pub(crate) fn has(&self, face: fontdb::ID, c: char) -> bool {
        contains(&self.charsets[self.faces[&face]], c)
    }

    /// 有 `chars` 里每个字的字符表是哪几份。
    pub(crate) fn charsets_with(&self, chars: &[char]) -> Vec<usize> {
        let Some(first) = chars.first() else {
            return (0..self.charsets.len()).collect();
        };
        let page = self.pages.get(&(u32::from(*first) >> 8));
        page.into_iter()
            .flatten()
            .copied()
            .filter(|position| {
                chars
                    .iter()
                    .all(|c| contains(&self.charsets[*position], *c))
            })
            .collect()
    }

    /// `face` 的字符表是第几份。
    pub(crate) fn charset_of(&self, face: fontdb::ID) -> usize {
        self.faces[&face]
    }
}

fn face_path(face: &fontdb::FaceInfo) -> Option<&Path> {
    match &face.source {
        fontdb::Source::File(path) | fontdb::Source::SharedFile(path, _) => Some(path),
        fontdb::Source::Binary(_) => None,
    }
}

fn contains(ranges: &[(u32, u32)], c: char) -> bool {
    let c = u32::from(c);
    let after = ranges.partition_point(|(first, _)| *first <= c);
    after > 0 && c <= ranges[after - 1].1
}

fn list_from_fontconfig() -> Option<String> {
    let output = Command::new("fc-list")
        .args(["--format", "%{file}\u{1f}%{index}\u{1f}%{charset}\u{1e}"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .inspect_err(|error| log::warn!("fc-list could not run: {error}"))
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// fontconfig 写的字符表：「20-7e a0 1f600-1f64f」，十六进制。
fn parse_charset(charset: &str) -> CodepointRanges {
    charset
        .split_ascii_whitespace()
        .filter_map(|range| {
            let (first, last) = range.split_once('-').unwrap_or((range, range));
            Some((
                u32::from_str_radix(first, 16).ok()?,
                u32::from_str_radix(last, 16).ok()?,
            ))
        })
        .collect()
}

fn charset_in_file(db: &fontdb::Database, id: fontdb::ID) -> CodepointRanges {
    db.with_face_data(id, |data, index| {
        let Ok(face) = skrifa::FontRef::from_index(data, index) else {
            return Vec::new();
        };
        let mut chars: Vec<u32> = face.charmap().mappings().map(|(c, _)| c).collect();
        chars.sort_unstable();
        let mut ranges: CodepointRanges = Vec::new();
        for c in chars {
            match ranges.last_mut() {
                Some((_, last)) if c <= *last + 1 => *last = c,
                _ => ranges.push((c, c)),
            }
        }
        ranges
    })
    .unwrap_or_default()
}
