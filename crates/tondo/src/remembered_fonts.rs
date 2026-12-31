//! 把 fontconfig 答的记在磁盘上：问一遍要读它的设置和所有字体的缓存，几百款字体时是打开窗口最慢的一步。字体、
//! 设置都没动过时答案不会变，下次打开直接用记住的；动过了、记录坏了就当没记过，照旧去问。

use std::ffi::OsString;
use std::hash::Hasher;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use cosmic_text::fontconfig_faces::FONT_LIST_FORMAT;

use crate::fontconfig::{Answers, CANDIDATE_FORMAT};

/// 问之前这么多秒以内动过的不记：文件时间最粗的两秒一格，读到的是动之前的还是之后的分不清。
const UNSETTLED_SECONDS: i64 = 2;

/// 会改变 fontconfig 怎么答的环境变量：去哪找设置和字体、名字按哪种语言给。
const ENVIRONMENT: [&str; 11] = [
    "FONTCONFIG_FILE",
    "FONTCONFIG_PATH",
    "FONTCONFIG_SYSROOT",
    "HOME",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_CURRENT_DESKTOP",
    "FC_LANG",
    "LC_ALL",
    "LC_CTYPE",
    "LANG",
];

/// 这个程序的记录在哪。一个程序一份：fontconfig 的规则可以只管某个程序。找不到用户的缓存目录时没有，每次都问。
pub(crate) fn record_file() -> Option<PathBuf> {
    let absolute = |variable| {
        std::env::var_os(variable)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let caches = absolute("XDG_CACHE_HOME").or_else(|| Some(absolute("HOME")?.join(".cache")))?;
    let program = std::env::current_exe().ok()?;
    Some(caches.join("tondo/fonts").join(program.file_name()?))
}

/// 在什么情形下问的；有一样不同，记住的就不算数。
pub(crate) fn circumstances(language: &str) -> String {
    let environment = ENVIRONMENT.map(|name| (name, std::env::var_os(name)));
    describe(language, &environment)
}

fn describe(language: &str, environment: &[(&str, Option<OsString>)]) -> String {
    format!(
        "{} {FONT_LIST_FORMAT:?} {CANDIDATE_FORMAT:?} {language} {environment:?}",
        env!("CARGO_PKG_VERSION")
    )
}

/// 一个路径动没动过看这几样。只看修改时间不够：有的系统把它们全设成一样的，换一套字体只换了 inode。
#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp([i64; 6]);

impl Stamp {
    /// 没有的、不让看的都是零：fontconfig 也读不到它，后来有了就和现在不一样。
    fn of(path: &Path) -> Self {
        std::fs::metadata(path).map_or(Self([0; 6]), |found| {
            Self([
                found.dev() as i64,
                found.ino() as i64,
                found.mtime(),
                found.mtime_nsec(),
                found.ctime(),
                found.ctime_nsec(),
            ])
        })
    }

    /// 最后一次动它是 1970 年以来的第几秒。
    fn last_change(self) -> i64 {
        let Self([_, _, modified, _, changed, _]) = self;
        modified.max(changed)
    }
}

/// 上次在同样的情形下问到的；没记过、记录坏了、字体或设置动过时没有。
pub(crate) fn recall(record: &Path, circumstances: &str) -> Option<Answers> {
    let stored = match std::fs::read(record) {
        Ok(stored) => stored,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return None,
        Err(error) => {
            tracing::warn!(%error, ?record, "could not read the remembered fonts; asking again");
            return None;
        }
    };
    let (checksum, content) = stored.split_first_chunk()?;
    if *checksum != checksum_of(content) {
        tracing::warn!(?record, "the remembered fonts are damaged; asking again");
        return None;
    }
    // 对得上就是我们写的，里面有什么、按什么先后都是定好的。
    let mut content = Content(content);
    if content.text() != circumstances {
        return None;
    }
    let sources: Vec<PathBuf> = (0..content.number())
        .map(|_| {
            let source = PathBuf::from(OsString::from_vec(content.bytes()));
            let stamp = Stamp(std::array::from_fn(|_| content.number()));
            (stamp == Stamp::of(&source)).then_some(source)
        })
        .collect::<Option<_>>()?;
    let family = |family: String| (!family.is_empty()).then_some(family);
    Some(Answers {
        sources,
        faces: content.text(),
        sans: family(content.text()),
        mono: family(content.text()),
        candidates: content.text(),
    })
}

/// 记下 `asked_at` 开始问到的。问之前刚动过、问的时候正在动的不记，等它停下来以后再问的那次记。
pub(crate) fn remember(
    record: &Path,
    circumstances: &str,
    answers: &Answers,
    asked_at: SystemTime,
) -> io::Result<()> {
    let asked_at = asked_at
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?;
    let unsettled_since = asked_at.as_secs() as i64 - UNSETTLED_SECONDS;
    let mut content = Vec::new();
    write_text(&mut content, circumstances);
    write_number(&mut content, answers.sources.len() as i64);
    for source in &answers.sources {
        let stamp = Stamp::of(source);
        if stamp.last_change() >= unsettled_since {
            return Ok(());
        }
        write_bytes(&mut content, source.as_os_str().as_bytes());
        for part in stamp.0 {
            write_number(&mut content, part);
        }
    }
    write_text(&mut content, &answers.faces);
    write_text(&mut content, answers.sans.as_deref().unwrap_or_default());
    write_text(&mut content, answers.mono.as_deref().unwrap_or_default());
    write_text(&mut content, &answers.candidates);

    let folder = record.parent().expect("记录在缓存目录里面");
    std::fs::create_dir_all(folder)?;
    // 不先写旁边再改名：写到一半、几个窗口一起写花了的，校验值对不上，下次照旧去问。
    std::fs::write(record, [&checksum_of(&content)[..], &content].concat())
}

fn checksum_of(content: &[u8]) -> [u8; 8] {
    let mut hasher = rustc_hash::FxHasher::default();
    hasher.write(content);
    hasher.finish().to_le_bytes()
}

fn write_number(content: &mut Vec<u8>, number: i64) {
    content.extend(number.to_le_bytes());
}

fn write_bytes(content: &mut Vec<u8>, bytes: &[u8]) {
    write_number(content, bytes.len() as i64);
    content.extend(bytes);
}

fn write_text(content: &mut Vec<u8>, text: &str) {
    write_bytes(content, text.as_bytes());
}

/// 核对过校验值的内容，按写的先后读。
struct Content<'a>(&'a [u8]);

impl Content<'_> {
    fn number(&mut self) -> i64 {
        let (number, rest) = self.0.split_first_chunk().expect("照写的先后读");
        self.0 = rest;
        i64::from_le_bytes(*number)
    }

    fn bytes(&mut self) -> Vec<u8> {
        let length = self.number() as usize;
        let (bytes, rest) = self.0.split_at(length);
        self.0 = rest;
        bytes.to_vec()
    }

    fn text(&mut self) -> String {
        String::from_utf8(self.bytes()).expect("写进去的是文字")
    }
}

#[cfg(test)]
#[path = "remembered_fonts_tests.rs"]
mod tests;
