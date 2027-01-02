use std::cmp::Ordering;
use std::ffi::OsStr;
use std::path::Path;
use std::time::SystemTime;

use crate::entry_record::EntryRecord;
use crate::{
    DirectoryEntry, DirectoryFilesystemMetadata, DirectoryMetadataState, DiscoveredDirectoryEntry,
    FileKind, ScanOptions,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SortField {
    Name,
    Size,
    Kind,
    Modified,
    /// 状态改变时间（ctime）。
    Changed,
}

impl SortField {
    /// 按它排要先读每个条目的文件信息（stat）；名字和类型在列目录时就有。
    pub fn needs_filesystem_metadata(self) -> bool {
        match self {
            Self::Name | Self::Kind => false,
            Self::Size | Self::Modified | Self::Changed => true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SortDirection {
    Ascending,
    Descending,
}

pub fn sort_entries(entries: &mut [DirectoryEntry], options: &ScanOptions) {
    let sorted = sort_entry_indices(entries, options)
        .into_iter()
        .map(|index| entries[index].clone())
        .collect::<Vec<_>>();
    entries.clone_from_slice(&sorted);
}

/// 排好的顺序：第几位是原来的第几个。
pub fn sort_entry_indices(entries: &[DirectoryEntry], options: &ScanOptions) -> Vec<usize> {
    let standings = entries
        .iter()
        .map(|entry| (entry.name(), SortStanding::of(entry, options)));
    sort_by_standing(standings, options.sort_direction)
}

/// 照每一项的名字和 [`SortStanding`] 排好的顺序：第几位是原来的第几个。一大批一起排，每个名字只算一次排序键。
pub fn sort_by_standing<'a>(
    items: impl Iterator<Item = (&'a OsStr, SortStanding)>,
    direction: SortDirection,
) -> Vec<usize> {
    let (names, standings): (Vec<_>, Vec<_>) = items.unzip();
    let names = NameSortKeys::new(names.into_iter());
    let mut order = (0..standings.len()).collect::<Vec<_>>();
    order.sort_unstable_by(|&left, &right| {
        standings[left].compare(&standings[right], direction, || names.compare(left, right))
    });
    order
}

/// 按 `options` 排序要的文件信息都齐了（按大小、时间排要等全部条目补完）。
pub fn sort_is_ready(entries: &[DirectoryEntry], options: &ScanOptions) -> bool {
    !options.sort_field.needs_filesystem_metadata()
        || entries
            .iter()
            .all(|entry| !entry.awaits_metadata(crate::DirectoryMetadataRequirement::Filesystem))
}

pub fn sort_discovered_entry_indices(
    entries: &[DiscoveredDirectoryEntry],
    options: &ScanOptions,
) -> Vec<usize> {
    let standings = entries.iter().map(|entry| {
        let standing = SortStanding::of_record(entry.record(), options);
        (entry.name(), standing)
    });
    sort_by_standing(standings, options.sort_direction)
}

/// 一个条目照这次的排法排在哪，除了名字（一样的再比名字）。扫描结果、界面条目、监视器报来的条目都走这一个：增量插入的
/// 位置和整目录重读排出来的必须一样。
///
/// 一个条目只读一次、拿读到的比：文件信息随时会在后台补上，边比边读的话同一个条目前后两次不一样，排序库发现前后矛盾
/// 就崩了。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SortStanding {
    after_folders: bool,
    readiness: Readiness,
    value: SortValue,
}

/// 按大小、时间排时，信息齐的在前，拿不到的其次，还没补的最后（不随升降序翻转）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Readiness {
    Known,
    Unavailable,
    Pending,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum SortValue {
    /// 只按名字排，或者不知道。
    NameOnly,
    Type(TypeStanding),
    Size(u64),
    Time(Option<SystemTime>),
}

impl SortStanding {
    pub fn of(entry: &DirectoryEntry, options: &ScanOptions) -> Self {
        Self::of_record(entry.record(), options)
    }

    /// 排在所有文件前面、按 `size` 排的文件夹（列表里按大小排时），还不知道的在最后。
    pub fn sized_folder(size: Option<u64>) -> Self {
        let (readiness, value) = match size {
            Some(size) => (Readiness::Known, SortValue::Size(size)),
            None => (Readiness::Pending, SortValue::NameOnly),
        };
        Self {
            after_folders: false,
            readiness,
            value,
        }
    }

    /// 不管文件夹在不在前那个设置，一律排在文件夹后面。
    pub fn after_folders(self) -> Self {
        Self {
            after_folders: true,
            ..self
        }
    }

    fn of_record(record: &EntryRecord, options: &ScanOptions) -> Self {
        let from_metadata = |value: fn(&DirectoryFilesystemMetadata) -> SortValue| match record
            .filesystem_metadata()
        {
            DirectoryMetadataState::Complete(metadata) => (Readiness::Known, value(metadata)),
            DirectoryMetadataState::Unavailable(_) => (Readiness::Unavailable, SortValue::NameOnly),
            DirectoryMetadataState::Pending => (Readiness::Pending, SortValue::NameOnly),
        };
        let (readiness, value) = match options.sort_field {
            SortField::Name => (Readiness::Known, SortValue::NameOnly),
            SortField::Kind => (
                Readiness::Known,
                SortValue::Type(TypeStanding::of(record.kind, record.name())),
            ),
            SortField::Size => from_metadata(|metadata| SortValue::Size(metadata.len)),
            SortField::Modified => from_metadata(|metadata| SortValue::Time(metadata.modified)),
            SortField::Changed => from_metadata(|metadata| SortValue::Time(metadata.changed)),
        };
        Self {
            after_folders: options.directories_first && record.kind != FileKind::Directory,
            readiness,
            value,
        }
    }

    /// `names` 是两者名字的先后：单个比较时现比，一大批一起排时查算好的排序键。
    pub fn compare(
        &self,
        other: &Self,
        direction: SortDirection,
        names: impl FnOnce() -> Ordering,
    ) -> Ordering {
        (self.after_folders, self.readiness)
            .cmp(&(other.after_folders, other.readiness))
            .then_with(|| {
                let ordering = self.value.cmp(&other.value).then_with(names);
                match direction {
                    SortDirection::Ascending => ordering,
                    SortDirection::Descending => ordering.reverse(),
                }
            })
    }
}

/// 两个条目的先后（见 [`SortStanding`]）。
pub fn compare_entries(
    left: &DirectoryEntry,
    right: &DirectoryEntry,
    options: &ScanOptions,
) -> Ordering {
    SortStanding::of(left, options).compare(
        &SortStanding::of(right, options),
        options.sort_direction,
        || compare_names(left.name(), right.name()),
    )
}

/// 说得出类型的后缀最长几个字节。
const LONGEST_TYPE_SUFFIX: usize = 10;

/// 名字的后缀说的是什么类型：小写，后面补零，没有就是空的。「报告.2026」「第1.5版」点后面那截不是类型：只认字母和数字、带着
/// 字母的。「类型」一栏写的、照它排的都从这里来，写着一样的才总挨在一起。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct TypeSuffix([u8; LONGEST_TYPE_SUFFIX]);

impl TypeSuffix {
    pub fn of(name: &OsStr) -> Self {
        let mut lowered = [0; LONGEST_TYPE_SUFFIX];
        let suffix = Path::new(name).extension().unwrap_or_default();
        let suffix = suffix.as_encoded_bytes();
        let says_type = suffix.iter().all(u8::is_ascii_alphanumeric)
            && suffix.iter().any(u8::is_ascii_alphabetic);
        if let Some(room) = lowered.get_mut(..suffix.len()).filter(|_| says_type) {
            room.copy_from_slice(suffix);
            room.make_ascii_lowercase();
        }
        Self(lowered)
    }

    pub fn as_str(&self) -> &str {
        let end = self.0.iter().position(|byte| *byte == 0);
        let written = &self.0[..end.unwrap_or(LONGEST_TYPE_SUFFIX)];
        std::str::from_utf8(written).expect("只有字母和数字")
    }
}

/// 按类型排时排在哪：文件夹、文件、链接、别的，文件再按后缀：同一种的挨在一起，没有后缀的在前。列表、正在传进来的占位、搜索
/// 结果都走这一个。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct TypeStanding {
    rank: u8,
    suffix: Option<TypeSuffix>,
}

impl TypeStanding {
    pub fn of(kind: FileKind, name: &OsStr) -> Self {
        let (rank, suffix) = match kind {
            FileKind::Directory => (0, None),
            FileKind::File => (1, Some(TypeSuffix::of(name))),
            FileKind::Symlink => (2, None),
            FileKind::Other => (3, None),
        };
        Self { rank, suffix }
    }
}

/// 名字按人读的顺序：不分大小写，连着的数字按数值比（`第2集` 在 `第10集` 前面）。这样比一样
/// 的（只差大小写、数字前面的 0）再按原始字节定先后，任何一批名字排出来只有一种顺序。不是
/// UTF-8 的字节当作替换字符比。
pub fn compare_names(left: &OsStr, right: &OsStr) -> Ordering {
    let (left, right) = (left.as_encoded_bytes(), right.as_encoded_bytes());
    natural_order(left, right).then_with(|| left.cmp(right))
}

fn natural_order(mut left: &[u8], mut right: &[u8]) -> Ordering {
    loop {
        let (Some(&left_byte), Some(&right_byte)) = (left.first(), right.first()) else {
            return right.is_empty().cmp(&left.is_empty());
        };
        let ordering = if left_byte.is_ascii_digit() && right_byte.is_ascii_digit() {
            let (left_digits, left_rest) = split_digit_run(left);
            let (right_digits, right_rest) = split_digit_run(right);
            (left, right) = (left_rest, right_rest);
            left_digits
                .len()
                .cmp(&right_digits.len())
                .then_with(|| left_digits.cmp(right_digits))
        } else if left_byte.is_ascii() && right_byte.is_ascii() {
            (left, right) = (&left[1..], &right[1..]);
            left_byte
                .to_ascii_lowercase()
                .cmp(&right_byte.to_ascii_lowercase())
        } else {
            let (left_char, left_width) = leading_char(left);
            let (right_char, right_width) = leading_char(right);
            (left, right) = (&left[left_width..], &right[right_width..]);
            folded_case(left_char).cmp(&folded_case(right_char))
        };
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
}

/// 一批名字各自的排序键：按字节比两个键，和 `natural_order` 比两个名字的先后一样（UTF-8 按
/// 字节比就是按码位比；一段数字记成 `0`、去掉前导 0 后的位数和这些数字，`0` 和任何不是数字
/// 的字比都与原来的数字比得一样）。一起排时每个名字只算一次键，比逐对现比快好几倍。
struct NameSortKeys<'a> {
    names: Vec<&'a [u8]>,
    keys: Vec<Vec<u8>>,
}

impl<'a> NameSortKeys<'a> {
    fn new(names: impl Iterator<Item = &'a OsStr>) -> Self {
        let names = names.map(OsStr::as_encoded_bytes).collect::<Vec<_>>();
        let keys = names.iter().map(|name| name_sort_key(name)).collect();
        Self { names, keys }
    }

    fn compare(&self, left: usize, right: usize) -> Ordering {
        self.keys[left]
            .cmp(&self.keys[right])
            .then_with(|| self.names[left].cmp(self.names[right]))
    }
}

fn name_sort_key(mut name: &[u8]) -> Vec<u8> {
    let mut key = Vec::with_capacity(name.len() + 8);
    while let Some(&byte) = name.first() {
        if byte.is_ascii_digit() {
            let (digits, rest) = split_digit_run(name);
            key.push(b'0');
            key.extend_from_slice(&(digits.len() as u32).to_be_bytes());
            key.extend_from_slice(digits);
            name = rest;
        } else if byte.is_ascii() {
            key.push(byte.to_ascii_lowercase());
            name = &name[1..];
        } else {
            let (character, width) = leading_char(name);
            let mut encoded = [0; 4];
            key.extend_from_slice(folded_case(character).encode_utf8(&mut encoded).as_bytes());
            name = &name[width..];
        }
    }
    key
}

/// 开头连着的数字去掉前导 0 后的那段，和后面剩下的。
fn split_digit_run(text: &[u8]) -> (&[u8], &[u8]) {
    let end = text
        .iter()
        .position(|byte| !byte.is_ascii_digit())
        .unwrap_or(text.len());
    let start = text[..end]
        .iter()
        .position(|byte| *byte != b'0')
        .unwrap_or(end);
    (&text[start..end], &text[end..])
}

/// 开头的一个字和它占几个字节；不是合法 UTF-8 的一个字节当替换字符。
fn leading_char(text: &[u8]) -> (char, usize) {
    let width = match text[0] {
        0x00..=0x7F => 1,
        0xC2..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF4 => 4,
        _ => 0,
    };
    match text
        .get(..width)
        .and_then(|encoded| std::str::from_utf8(encoded).ok())
        .and_then(|encoded| encoded.chars().next())
    {
        Some(character) => (character, width),
        None => (char::REPLACEMENT_CHARACTER, 1),
    }
}

fn folded_case(character: char) -> char {
    if character.is_ascii() {
        character.to_ascii_lowercase()
    } else {
        character.to_lowercase().next().unwrap_or(character)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Duration;

    use super::*;
    use crate::EntryMetadata;

    fn file_changed_at(name: &str, changed_seconds: u64) -> DirectoryEntry {
        DirectoryEntry::new(
            PathBuf::from("/folder").join(name),
            FileKind::File,
            EntryMetadata {
                // 修改时间和状态改变时间反着来：排序必须看对字段。
                modified: Some(
                    SystemTime::UNIX_EPOCH + Duration::from_secs(1000 - changed_seconds),
                ),
                changed: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(changed_seconds)),
                ..EntryMetadata::default()
            },
            false,
        )
    }

    #[test]
    fn sorting_by_status_change_time_uses_ctime_not_the_modified_time() {
        let mut entries = vec![
            file_changed_at("b", 30),
            file_changed_at("a", 10),
            file_changed_at("c", 20),
        ];
        let options = ScanOptions {
            sort_field: SortField::Changed,
            ..ScanOptions::default()
        };

        sort_entries(&mut entries, &options);

        let names: Vec<_> = entries
            .iter()
            .map(|entry| entry.name().to_owned())
            .collect();
        assert_eq!(names, ["a", "c", "b"]);
    }

    /// 名字的顺序：数字按数值，大小写不分，只差这些的再按原样定先后。
    #[test]
    fn names_sort_by_number_value_and_ignore_case() {
        let mut names = [
            "img10.jpg",
            "Img2.jpg",
            "img2.jpg",
            "img02.jpg",
            "Zebra",
            "apple",
            "第10集",
            "第2集",
            "img1.jpg",
            "Ä",
            "a",
        ]
        .map(OsStr::new);
        names.sort_by(|left, right| compare_names(left, right));
        assert_eq!(
            names.map(|name| name.to_str().unwrap()),
            [
                "a",
                "apple",
                "img1.jpg",
                "Img2.jpg",
                "img02.jpg",
                "img2.jpg",
                "img10.jpg",
                "Zebra",
                "Ä",
                "第2集",
                "第10集",
            ]
        );
    }

    /// 「类型」那一栏写的是「PNG 图片」「PDF 文档」：照它排，同一种的要挨在一起，不能只分文件夹、文件。
    #[test]
    fn sorting_by_type_keeps_files_of_one_suffix_together() {
        let entry = |name: &str, kind| {
            DirectoryEntry::new(
                PathBuf::from("/folder").join(name),
                kind,
                EntryMetadata::default(),
                false,
            )
        };
        let mut entries = vec![
            entry("a.png", FileKind::File),
            entry("b.pdf", FileKind::File),
            entry("c.PNG", FileKind::File),
            entry("readme", FileKind::File),
            entry("d.pdf", FileKind::File),
            entry("report.2026", FileKind::File),
            entry("a.verylongsuffix", FileKind::File),
            entry("z.app", FileKind::Directory),
            entry("l.pdf", FileKind::Symlink),
        ];
        let options = ScanOptions {
            sort_field: SortField::Kind,
            ..ScanOptions::default()
        };

        sort_entries(&mut entries, &options);

        let names: Vec<_> = entries
            .iter()
            .map(|entry| entry.name().to_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "z.app",
                "a.verylongsuffix",
                "readme",
                "report.2026",
                "b.pdf",
                "d.pdf",
                "a.png",
                "c.PNG",
                "l.pdf"
            ]
        );
    }

    /// 一大批一起排用的排序键和逐对比较排出同一个顺序。
    #[test]
    fn sort_keys_order_names_like_the_comparison() {
        use std::os::unix::ffi::OsStrExt;
        let mut names = (0..400u32)
            .map(|index| {
                let number = index.wrapping_mul(2_654_435_761) % 97;
                match index % 5 {
                    0 => format!("IMG_{number:03}.jpg").into_bytes(),
                    1 => format!("img_{number}.JPG").into_bytes(),
                    2 => format!("照片{number}").into_bytes(),
                    3 => format!("Ä{number}b").into_bytes(),
                    _ => [b"x".as_slice(), &[0xff, b'0' + (index % 10) as u8]].concat(),
                }
            })
            .collect::<Vec<_>>();
        names.push(b"9".to_vec());
        names.push(b"10".to_vec());
        names.push(b"/".to_vec());
        let names = names
            .iter()
            .map(|name| OsStr::from_bytes(name))
            .collect::<Vec<_>>();
        let keys = NameSortKeys::new(names.iter().copied());
        let mut by_keys = (0..names.len()).collect::<Vec<_>>();
        by_keys.sort_by(|&left, &right| keys.compare(left, right));
        let mut by_comparison = (0..names.len()).collect::<Vec<_>>();
        by_comparison.sort_by(|&left, &right| compare_names(names[left], names[right]));
        assert_eq!(by_keys, by_comparison);
    }

    /// 比较对任何名字都前后一致：不合法的 UTF-8 也排得进去，同一批名字怎么打乱都排成一种顺序。
    #[test]
    fn name_order_is_total_even_for_names_that_are_not_utf8() {
        use std::os::unix::ffi::OsStrExt;
        let names = [
            OsStr::from_bytes(b"b\xff"),
            OsStr::new("b"),
            OsStr::new("B"),
            OsStr::from_bytes(b"\xfe"),
            OsStr::new("b2"),
            OsStr::new("b10"),
        ];
        let mut forward = names;
        let mut backward = names;
        backward.reverse();
        forward.sort_by(|left, right| compare_names(left, right));
        backward.sort_by(|left, right| compare_names(left, right));
        assert_eq!(forward, backward);
        for pair in forward.windows(2) {
            assert_eq!(compare_names(pair[0], pair[1]), Ordering::Less);
        }
    }

    #[test]
    fn only_name_and_kind_sort_without_reading_file_information() {
        assert!(!SortField::Name.needs_filesystem_metadata());
        assert!(!SortField::Kind.needs_filesystem_metadata());
        for field in [SortField::Size, SortField::Modified, SortField::Changed] {
            assert!(field.needs_filesystem_metadata(), "{field:?}");
        }
    }

    /// 改修改时间本身就是一次状态改变：ctime 落在「现在」，和改成 2001 年的修改时间不是一回事。
    #[test]
    fn status_change_time_follows_metadata_changes_not_the_modified_time() {
        let directory = tempfile::tempdir().expect("temp directory");
        let path = directory.path().join("file");
        std::fs::write(&path, b"x").expect("write file");
        let long_ago = filetime::FileTime::from_unix_time(978_307_200, 0);
        filetime::set_file_mtime(&path, long_ago).expect("set modified time");
        let before = SystemTime::now() - Duration::from_secs(60);

        let metadata = std::fs::metadata(&path).expect("metadata");
        let changed = crate::status_changed(&metadata).expect("ctime");

        assert_eq!(
            metadata.modified().expect("modified"),
            SystemTime::UNIX_EPOCH + Duration::from_secs(978_307_200)
        );
        assert!(changed > before, "{changed:?}");
    }

    /// 按大小排着的时候，后台正好把文件信息一个个补上：同一个条目不能前一次比是「还没补」、后一次比是一百兆，排序库
    /// 发现前后矛盾就崩。
    #[test]
    fn file_information_arriving_while_sorting_does_not_contradict_itself() {
        let options = ScanOptions {
            sort_field: SortField::Size,
            ..ScanOptions::default()
        };
        for _ in 0..40 {
            let entries: Vec<_> = (0..3000_u64)
                .map(|index| {
                    DirectoryEntry::new(
                        PathBuf::from(format!("/folder/{index}")),
                        FileKind::File,
                        EntryMetadata::pending(),
                        false,
                    )
                })
                .collect();
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    for (index, entry) in entries.iter().enumerate() {
                        let known = DirectoryFilesystemMetadata {
                            len: (index as u64).wrapping_mul(2_654_435_761) % 4096,
                            modified: None,
                            accessed: None,
                            created: None,
                            changed: None,
                            readonly: false,
                            permissions_mode: None,
                            user_id: None,
                            group_id: None,
                            link_target: None,
                        };
                        let cell = &entry.record().filesystem_metadata;
                        cell.set(Ok(known)).expect("只补一次");
                        // 和排序差不多快：整趟排序里一直有新补上的。
                        for _ in 0..100 {
                            std::hint::spin_loop();
                        }
                    }
                });
                let mut order = sort_entry_indices(&entries, &options);
                order.sort_unstable();
                assert!(order.into_iter().eq(0..entries.len()));
            });
        }
    }
}
