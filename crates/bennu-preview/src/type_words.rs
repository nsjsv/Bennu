//! 「类型」写成人看得懂的话：「PNG 图片」「Word 文档」「Rust 源码」。只看后缀、查一张表，不读文件：一屏几百行、滚动的每一帧
//! 都要写。认不出的不猜，只说是文件（后缀名字里本来就有）。

use std::path::Path;

use bennu_localization::tr;

/// 表里最长的后缀。
const LONGEST_SUFFIX: usize = 10;

pub(crate) fn file_type_words(name: &str) -> String {
    let mut lowered = [0; LONGEST_SUFFIX];
    let suffix = Path::new(name)
        .extension()
        .and_then(|suffix| lowered.get_mut(..suffix.len()).zip(Some(suffix)))
        .and_then(|(lowered, suffix)| {
            lowered.copy_from_slice(suffix.as_encoded_bytes());
            lowered.make_ascii_lowercase();
            std::str::from_utf8(lowered).ok()
        });
    suffix.and_then(known_type).unwrap_or_else(|| tr!("File"))
}

fn known_type(suffix: &str) -> Option<String> {
    let upper = || suffix.to_ascii_uppercase();
    let words = match suffix {
        "jpg" | "jpeg" | "jpe" | "jfif" => tr!("%1 Image", "JPEG"),
        "tif" | "tiff" => tr!("%1 Image", "TIFF"),
        "png" | "apng" | "gif" | "webp" | "bmp" | "svg" | "heic" | "heif" | "avif" | "ico"
        | "psd" | "xcf" | "jxl" | "raw" | "dng" | "cr2" | "cr3" | "nef" | "arw" => {
            tr!("%1 Image", upper())
        }
        "mp4" | "m4v" | "mkv" | "avi" | "mov" | "webm" | "flv" | "wmv" | "m2ts" | "mts" | "mpg"
        | "mpeg" | "ogv" | "3gp" | "asf" | "rm" | "rmvb" | "vob" | "f4v" | "divx" => {
            tr!("%1 Video", upper())
        }
        "mp3" | "flac" | "wav" | "ogg" | "oga" | "m4a" | "aac" | "opus" | "wma" | "aiff"
        | "aif" | "alac" | "ape" | "mka" | "mid" | "midi" | "amr" | "dsf" => {
            tr!("%1 Audio", upper())
        }
        "srt" | "ass" | "ssa" | "vtt" | "lrc" => tr!("Subtitles"),
        "pdf" | "odt" | "rtf" | "ps" | "djvu" => tr!("%1 Document", upper()),
        "doc" | "docx" | "dot" | "dotx" => tr!("%1 Document", "Word"),
        "md" | "markdown" => tr!("%1 Document", "Markdown"),
        "tex" => tr!("%1 Document", "TeX"),
        "xls" | "xlsx" | "xlsm" => tr!("%1 Spreadsheet", "Excel"),
        "ods" | "csv" | "tsv" => tr!("%1 Spreadsheet", upper()),
        "ppt" | "pptx" => tr!("%1 Slides", "PowerPoint"),
        "odp" | "key" => tr!("%1 Slides", upper()),
        "epub" | "mobi" | "azw" | "azw3" | "fb2" => tr!("%1 E-Book", upper()),
        "txt" => tr!("Plain Text"),
        "log" => tr!("Log"),
        "html" | "htm" | "xhtml" => tr!("Web Page"),
        "json" | "jsonl" | "yaml" | "yml" | "toml" | "xml" | "ini" | "conf" | "env" | "lock" => {
            tr!("%1 Data", upper())
        }
        "db" | "sqlite" | "sqlite3" => tr!("Database"),
        "zip" | "tar" | "gz" | "tgz" | "bz2" | "tbz" | "tbz2" | "xz" | "txz" | "7z" | "rar"
        | "zst" | "lz4" | "br" | "z" | "lz" | "jar" | "cab" => tr!("%1 Archive", upper()),
        "iso" | "img" | "dmg" | "qcow2" | "vmdk" | "vdi" => tr!("Disk Image"),
        "deb" | "rpm" | "flatpak" | "flatpakref" | "appimage" | "apk" | "snap" | "msi" => {
            tr!("%1 Package", upper())
        }
        "exe" => tr!("Windows Program"),
        "desktop" => tr!("Launcher"),
        "sh" | "bash" | "zsh" | "fish" | "bat" | "cmd" | "ps1" => tr!("Script"),
        "so" | "dll" | "dylib" | "a" => tr!("Library"),
        "ttf" | "otf" | "ttc" | "woff" | "woff2" => tr!("%1 Font", upper()),
        "torrent" => tr!("Torrent"),
        "css" | "scss" | "sass" | "less" | "sql" | "php" | "vue" => tr!("%1 Source", upper()),
        _ => tr!("%1 Source", language_of(suffix)?),
    };
    Some(words)
}

fn language_of(suffix: &str) -> Option<&'static str> {
    Some(match suffix {
        "rs" => "Rust",
        "py" | "pyw" => "Python",
        "js" | "mjs" | "cjs" | "jsx" => "JavaScript",
        "ts" | "tsx" => "TypeScript",
        "c" | "h" => "C",
        "cpp" | "cc" | "cxx" | "hpp" | "hh" => "C++",
        "cs" => "C#",
        "java" => "Java",
        "kt" | "kts" => "Kotlin",
        "go" => "Go",
        "rb" => "Ruby",
        "swift" => "Swift",
        "lua" => "Lua",
        "dart" => "Dart",
        "zig" => "Zig",
        "hs" => "Haskell",
        "pl" | "pm" => "Perl",
        "ex" | "exs" => "Elixir",
        "nix" => "Nix",
        "qml" => "QML",
        "r" => "R",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_type_reads_like_words_and_an_unknown_one_is_not_guessed() {
        for (name, expected) in [
            ("照片.JPG", "JPEG Image"),
            ("a.b.png", "PNG Image"),
            ("报告.docx", "Word Document"),
            ("backup.tar.zst", "ZST Archive"),
            ("main.rs", "Rust Source"),
            ("index.ts", "TypeScript Source"),
            ("report.2026", "File"),
            ("没有后缀", "File"),
            (".bashrc", "File"),
            ("a.后缀特别特别特别长", "File"),
            ("a.", "File"),
        ] {
            assert_eq!(file_type_words(name), expected, "{name}");
        }
    }
}
