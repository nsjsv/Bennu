//! 包里存的名字 → 显示用的名字。中文 Windows 打的 zip 多半按 GBK 存名字又不标 UTF-8，7z 在
//! Linux 上原样吐出这些字节（`-mcp` 不起作用）。一层一层认：Linux 上打的包里，UTF-8 的文件夹下面也会有一个
//! 老编码的文件。不是 UTF-8 的拼起来一起识别编码——单个名字只有几个字，谁也猜不准。

use encoding_rs::UTF_8;

use crate::text_encoding::sniff_text_encoding;

pub(crate) fn decode_member_names<'a>(
    stored_paths: impl Iterator<Item = &'a [u8]> + Clone,
) -> Vec<String> {
    let levels = || {
        stored_paths
            .clone()
            .flat_map(|stored| stored.split(|byte| *byte == b'/'))
    };
    let undecoded = levels()
        .filter(|level| std::str::from_utf8(level).is_err())
        .collect::<Vec<_>>();
    let encoding = match undecoded.is_empty() {
        true => UTF_8,
        false => sniff_text_encoding(&undecoded.join(&b'\n'), true)
            .map_or(UTF_8, |sniffed| sniffed.encoding),
    };
    // 两个字节的 UTF-8（ģ）也可能是一个 GBK 的字（模）；三个字节的（汉字）凑不出这么巧，有它就说明包里真有
    // UTF-8 的名字。一个字节一个字的编码没有这回事。
    let has_utf8 = encoding.is_single_byte()
        || levels().any(|level| {
            std::str::from_utf8(level)
                .is_ok_and(|text| text.chars().any(|character| character.len_utf8() > 2))
        });
    // 解不了的字节变成替换字符，名字至少能看、能点开。
    let decode = |level: &[u8]| match std::str::from_utf8(level) {
        Ok(text) if has_utf8 || text.is_ascii() => text.to_owned(),
        _ => encoding.decode_without_bom_handling(level).0.into_owned(),
    };
    stored_paths
        .map(|stored| {
            stored
                .split(|byte| *byte == b'/')
                .map(decode)
                .collect::<Vec<_>>()
                .join("/")
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(paths: &[&[u8]]) -> Vec<String> {
        decode_member_names(paths.iter().copied())
    }

    #[test]
    fn utf8_names_stay_and_gbk_names_are_recognised_together() {
        let names = [
            "文档/",
            "文档/年度报告.txt",
            "照片/毕业合影.jpg",
            "说明.txt",
        ];
        let gbk = names
            .iter()
            .map(|name| encoding_rs::GBK.encode(name).0.into_owned())
            .collect::<Vec<_>>();
        let mut stored = vec![&b"readme.md"[..], "已是UTF-8.txt".as_bytes()];
        stored.extend(gbk.iter().map(Vec::as_slice));

        let decoded = decode(&stored);
        assert_eq!(decoded[0], "readme.md");
        assert_eq!(decoded[1], "已是UTF-8.txt");
        assert_eq!(decoded[2..], names.map(str::to_owned));
    }

    /// Linux 上打的包：文件夹是 UTF-8 的，里面混着一个老编码的名字。
    #[test]
    fn a_folder_in_utf8_keeps_its_name_whatever_it_holds() {
        let mut inside = "照片/".as_bytes().to_vec();
        inside.extend_from_slice(&encoding_rs::GBK.encode("毕业合影.jpg").0);

        let decoded = decode(&["照片/".as_bytes(), "é/".as_bytes(), &inside]);

        assert_eq!(decoded, ["照片/", "é/", "照片/毕业合影.jpg"]);
    }

    /// 「模」的 GBK 字节正好也是合法的 UTF-8（ģ）：整个包都是 GBK 时它也是。
    #[test]
    fn a_short_gbk_name_that_looks_like_utf8_follows_the_others() {
        let gbk = ["模/", "模/年度报告.txt", "说明文档.txt"]
            .map(|name| encoding_rs::GBK.encode(name).0.into_owned());
        assert_eq!(std::str::from_utf8(&gbk[0]), Ok("ģ/"));

        let decoded = decode(&gbk.each_ref().map(Vec::as_slice));

        assert_eq!(decoded, ["模/", "模/年度报告.txt", "说明文档.txt"]);
        assert_eq!(decode(&[&gbk[0]]), ["ģ/"]);
    }
}
