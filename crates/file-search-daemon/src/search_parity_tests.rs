//! 共享语料：同一批文件既经正式写入路径进索引，又留在磁盘上给本地回退；同一组查询两边
//! 执行，命中集合必须相同（名称、大小写、变音、全角、中文、1–2 个字、多段后缀、大小与时间）。
//!
//! `any_query_finds_the_same_in_the_index_and_on_the_disk` 的语料和查询都是随便配的：`SEARCH_PARITY_SECONDS`
//! 跑多久（不给跑一棵树），`SEARCH_PARITY_SEED` 从哪个种子起。

use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

use file_search::search_directory_fallback;
use tempfile::tempdir;
use tokio_util::sync::CancellationToken;

use crate::config::SearchExcludeRules;
use crate::database::{EntryStageProgress, IndexedEntryStageState, IndexedFile, SearchDatabase};
use crate::extractor::ExtractionStatus;
use crate::filesystem::{display_name, file_time_ms};
use crate::model::{
    normalize_extension_tokens, SearchEntryTypeRule, SearchFileKind, SearchFilters, SearchHit,
    SearchMatchMode, SearchOrder, SearchQuery, SearchScope, SearchSortDirection, SearchSortField,
    SearchTextScope, SizeRange, TagFilter, TimeRange,
};
use crate::query_state::QueryState;
use file_search::mime::{type_for_name_only, MimeDatabase};

const CORPUS: &[(&str, usize)] = &[
    ("年度报告.pdf", 10),
    ("docs/季度报告摘要.txt", 20),
    ("report_2024.pdf", 30),
    ("MyReport.docx", 40),
    ("Ärger.md", 0),
    ("ＲＥＰＯＲＴ２０２５.txt", 50),
    ("backup.tar.gz", 60),
    ("archive.tar", 70),
    ("notes.gz", 80),
    ("docs/Crème brûlée.txt", 5),
];

fn index_directory(database: &SearchDatabase, directory: &Path) {
    for entry in fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        let metadata = fs::symlink_metadata(&path).unwrap();
        let kind = if metadata.is_dir() {
            SearchFileKind::Directory
        } else {
            SearchFileKind::File
        };
        database
            .upsert_file(&IndexedFile {
                path: path.clone(),
                parent_path: path.parent().unwrap().to_path_buf(),
                display_name: display_name(&path),
                kind,
                size: metadata.len(),
                modified_ms: file_time_ms(metadata.modified().ok()),
                accessed_ms: file_time_ms(metadata.accessed().ok()),
                created_ms: file_time_ms(metadata.created().ok()),
                mime_type: (kind == SearchFileKind::File)
                    .then(|| type_for_name_only(&MimeDatabase::system(), &path))
                    .flatten(),
                stage_state: IndexedEntryStageState {
                    metadata: EntryStageProgress::Complete,
                    content: EntryStageProgress::Complete,
                },
                content: None,
                extraction_status: ExtractionStatus::Unsupported,
                mtime_ns: None,
                ctime_ns: None,
                tags: file_core::read_tags(&path).unwrap(),
            })
            .unwrap();
        if kind == SearchFileKind::Directory {
            index_directory(database, &path);
        }
    }
}

fn directory_query(root: &Path, terms: &str, filters: SearchFilters) -> SearchQuery {
    SearchQuery {
        query_id: 1,
        terms: terms.to_owned(),
        text_scope: SearchTextScope::NameOnly,
        match_mode: SearchMatchMode::Plain,
        scope: SearchScope::Directory(root.to_path_buf()),
        recursive: true,
        filters,
        order: SearchOrder::Relevance,
        limit: 200,
        cursor: None,
    }
}

fn index_names(database: &SearchDatabase, query: &SearchQuery) -> BTreeSet<String> {
    database
        .search(query, &QueryState::default())
        .unwrap()
        .hits
        .into_iter()
        .map(|hit| hit.display_name)
        .collect()
}

fn fallback_names(query: &SearchQuery) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    search_directory_fallback(
        query,
        &SearchExcludeRules::new(Vec::new()),
        &CancellationToken::new(),
        |batch| {
            names.extend(batch.into_iter().map(|hit| hit.display_name));
            std::ops::ControlFlow::Continue(())
        },
    )
    .unwrap();
    names
}

#[test]
fn index_and_fallback_return_the_same_hits_for_the_same_query() {
    let corpus = tempdir().unwrap();
    for (relative, size) in CORPUS {
        let path = corpus.path().join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, vec![b'x'; *size]).unwrap();
    }
    let database = SearchDatabase::in_memory().unwrap();
    index_directory(&database, corpus.path());
    let modified_ms = file_time_ms(
        fs::metadata(corpus.path().join("年度报告.pdf"))
            .unwrap()
            .modified()
            .ok(),
    )
    .unwrap();

    let extensions = |tokens: &[&str]| SearchFilters {
        extensions: tokens.iter().map(|token| (*token).to_owned()).collect(),
        ..SearchFilters::default()
    };
    let cases = [
        ("报告", SearchFilters::default()),
        ("报", SearchFilters::default()),
        ("baogao", SearchFilters::default()),
        ("ndb", SearchFilters::default()),
        ("bg pdf", SearchFilters::default()),
        ("repo", SearchFilters::default()),
        ("REPORT", SearchFilters::default()),
        ("report 2025", SearchFilters::default()),
        ("arger", SearchFilters::default()),
        ("creme", SearchFilters::default()),
        ("t_2", SearchFilters::default()),
        ("docs", SearchFilters::default()),
        ("", extensions(&["tar.gz"])),
        ("", extensions(&["gz"])),
        ("", extensions(&["TAR"])),
        (
            "",
            SearchFilters {
                size: Some(SizeRange {
                    min_bytes: 1,
                    max_bytes: Some(40),
                }),
                ..SearchFilters::default()
            },
        ),
        (
            "",
            SearchFilters {
                modified: Some(TimeRange {
                    start_ms: modified_ms - 60_000,
                    end_ms: modified_ms + 60_000,
                }),
                ..SearchFilters::default()
            },
        ),
    ];
    for (terms, filters) in cases {
        let mut filters = filters;
        filters.extensions = filters
            .extensions
            .iter()
            .flat_map(|token| normalize_extension_tokens(token).unwrap())
            .collect();
        let query = directory_query(corpus.path(), terms, filters);

        let index = index_names(&database, &query);
        let fallback = fallback_names(&query);

        assert!(
            !index.is_empty() || terms == "report 2025",
            "{terms:?} found nothing"
        );
        assert_eq!(index, fallback, "{terms:?} {:?}", query.filters);
    }
}

/// 名字不是 UTF-8 的：找到的是它的名字，不是整条路径。
#[test]
fn an_undecodable_name_is_not_found_by_its_folder() {
    let corpus = tempdir().unwrap();
    let folder = corpus.path().join("reports");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join(OsString::from_vec(b"a\xff.txt".to_vec())), "").unwrap();
    let database = SearchDatabase::in_memory().unwrap();
    index_directory(&database, corpus.path());

    let query = directory_query(corpus.path(), "reports", SearchFilters::default());
    let found = BTreeSet::from(["reports".to_owned()]);
    assert_eq!(index_names(&database, &query), found);
    assert_eq!(fallback_names(&query), found);
}

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % sides
    }

    fn pick<'a, T>(&mut self, from: &'a [T]) -> &'a T {
        &from[self.roll(from.len())]
    }
}

const PIECES: [&str; 48] = [
    "a",
    "B",
    "re",
    "port",
    "Report",
    "2024",
    "年",
    "度",
    "报告",
    "重庆",
    "长",
    "é",
    "e\u{301}",
    "Ä",
    "ß",
    "SS",
    "İ",
    "ı",
    "Σ",
    "ς",
    "ﬁ",
    "Ｒ",
    "が",
    "か\u{3099}",
    "한",
    "ᄒ",
    "ж",
    "Й",
    "ǆ",
    "½",
    "①",
    "😀",
    "👨\u{200d}👩",
    " ",
    "  ",
    ".",
    "..",
    "-",
    "_",
    "'",
    "\"",
    "%",
    "*",
    "?",
    "[x]",
    "\\",
    "(1)",
    "\u{301}",
];
const SUFFIXES: [&str; 8] = ["", ".txt", ".PDF", ".tar.gz", ".gz", ".jpég", ".d", "."];
const TAGS: [&str; 5] = ["工作", "工作/发票", "Work", "a", "É"];
/// 名字里那几个汉字的读音。
const SPELLED: [(char, &[&str]); 8] = [
    ('年', &["nian", "n"]),
    ('度', &["du", "d"]),
    ('报', &["bao", "b"]),
    ('告', &["gao", "g"]),
    ('重', &["zhong", "chong", "z", "c"]),
    ('庆', &["qing", "q"]),
    ('长', &["chang", "zhang", "c"]),
    ('한', &["han"]),
];

fn plant(dice: &mut Dice, directory: &Path, depth: usize) {
    for _ in 0..4 + dice.roll(14) {
        let mut name = String::new();
        for _ in 0..1 + dice.roll(5) {
            name.push_str(dice.pick(&PIECES));
        }
        name.push_str(dice.pick(&SUFFIXES));
        let mut name = OsString::from(name).into_vec();
        if dice.roll(30) == 0 {
            name.push(0xff);
        }
        let path = directory.join(OsString::from_vec(name.clone()));
        // 点开头的不进索引，也不扫。
        if name.starts_with(b".") || path.symlink_metadata().is_ok() {
            continue;
        }
        if dice.roll(4) == 0 && depth < 3 {
            fs::create_dir(&path).unwrap();
            plant(dice, &path, depth + 1);
        } else {
            fs::write(&path, vec![b'x'; *dice.pick(&[0, 1, 5, 5, 300])]).unwrap();
        }
        if dice.roll(4) == 0 {
            let tags = [*dice.pick(&TAGS), *dice.pick(&TAGS)].join(",");
            xattr::set(&path, file_core::TAGS_ATTRIBUTE, tags.as_bytes()).unwrap();
        }
        let modified = UNIX_EPOCH + Duration::from_secs(1_000_000 + dice.roll(5) as u64);
        fs::File::open(&path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
    }
}

fn everything(directory: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        found.push(path.clone());
        if path.is_dir() {
            everything(&path, found);
        }
    }
}

/// 某个名字里的一段，换换写法。
fn some_term(dice: &mut Dice, name: &str) -> String {
    let characters = name.chars().collect::<Vec<_>>();
    let start = dice.roll(characters.len());
    let length = 1 + dice.roll(5);
    let piece = characters[start..characters.len().min(start + length)].iter();
    match dice.roll(6) {
        0 => piece.collect::<String>().to_uppercase(),
        1 => piece.collect::<String>().to_lowercase(),
        2 | 3 => piece
            .map(
                |character| match SPELLED.iter().find(|(han, _)| han == character) {
                    Some((_, spelled)) => (*dice.pick(spelled)).to_owned(),
                    None => character.to_string(),
                },
            )
            .collect(),
        _ => piece.collect(),
    }
}

fn some_query(dice: &mut Dice, all: &[PathBuf], folders: &[PathBuf]) -> SearchQuery {
    let name = display_name(dice.pick(all));
    let mut terms = (0..dice.roll(4))
        .map(|_| match dice.roll(5) {
            0 => {
                let other = display_name(dice.pick(all));
                some_term(dice, &other)
            }
            _ => some_term(dice, &name),
        })
        .collect::<Vec<_>>()
        .join(dice.pick::<&str>(&[" ", "  ", "\t"]));
    let match_mode = *dice.pick(&[
        SearchMatchMode::Plain,
        SearchMatchMode::Plain,
        SearchMatchMode::PlainOrSimilar,
        SearchMatchMode::Regex,
    ]);
    if match_mode == SearchMatchMode::Regex {
        let literal = |character: char| match character.is_ascii_punctuation() {
            true => format!("\\{character}"),
            false => character.to_string(),
        };
        terms = terms.chars().map(literal).collect();
        terms = match dice.roll(4) {
            0 => format!("^{terms}"),
            1 => format!("{terms}$"),
            2 => format!("{terms}.*[a-z]"),
            _ => terms,
        };
    }
    let mut filters = SearchFilters::default();
    if dice.roll(5) == 0 {
        let suffix = *dice.pick(&["txt", "pdf", "tar.gz", "gz", "jpeg", "d"]);
        filters.extensions = normalize_extension_tokens(suffix).unwrap();
    }
    if dice.roll(5) == 0 {
        filters.size = Some(SizeRange {
            min_bytes: *dice.pick(&[0, 1, 5, 6]),
            max_bytes: *dice.pick(&[None, Some(5), Some(300), Some(301)]),
        });
    }
    if dice.roll(5) == 0 {
        let start_ms = 1_000_000_000 + dice.roll(5) as i64 * 1_000;
        let end_ms = start_ms + dice.roll(3) as i64 * 1_000;
        filters.modified = Some(TimeRange { start_ms, end_ms });
    }
    if dice.roll(5) == 0 {
        for _ in 0..=dice.roll(2) {
            let tag = TagFilter {
                name: (*dice.pick(&["工作", "工作/发票", "work", "é", "A"])).to_owned(),
                color: None,
            };
            match dice.roll(3) {
                0 => filters.tags.exclude(tag),
                _ => filters.tags.want(tag),
            }
        }
        if filters.tags.wanted.len() > 1 && dice.roll(2) == 0 {
            filters.tags.turn_join();
        }
    }
    if dice.roll(6) == 0 {
        let kind = *dice.pick(&[SearchFileKind::File, SearchFileKind::Directory]);
        filters
            .entry_type_rules
            .push(SearchEntryTypeRule::Kind(kind));
    }
    let order = match dice.roll(2) {
        0 => SearchOrder::Relevance,
        _ => SearchOrder::Field {
            field: *dice.pick(&[
                SearchSortField::Name,
                SearchSortField::Location,
                SearchSortField::Size,
                SearchSortField::Kind,
                SearchSortField::Modified,
            ]),
            direction: *dice.pick(&[
                SearchSortDirection::Ascending,
                SearchSortDirection::Descending,
            ]),
            directories_first: dice.roll(2) == 0,
        },
    };
    SearchQuery {
        match_mode,
        recursive: dice.roll(4) > 0,
        order,
        limit: *dice.pick(&[1, 3, 50, 200]),
        ..directory_query(dice.pick(folders), &terms, filters)
    }
}

/// 一页一页翻到底。
fn every_page(database: &SearchDatabase, query: &SearchQuery) -> Vec<SearchHit> {
    let state = QueryState::default();
    let mut query = query.clone();
    let mut hits = Vec::new();
    loop {
        let page = database.search(&query, &state).unwrap();
        hits.extend(page.hits);
        assert_eq!(page.finished, page.next_cursor.is_none());
        query.cursor = page.next_cursor;
        if query.cursor.is_none() {
            return hits;
        }
    }
}

fn scanned(query: &SearchQuery) -> Vec<SearchHit> {
    let mut hits = Vec::new();
    search_directory_fallback(
        query,
        &SearchExcludeRules::new(Vec::new()),
        &CancellationToken::new(),
        |batch| {
            hits.extend(batch);
            std::ops::ControlFlow::Continue(())
        },
    )
    .unwrap();
    hits
}

/// `SearchOrder` 上写的规矩。
fn in_order(left: &SearchHit, right: &SearchHit, order: SearchOrder) -> Ordering {
    let SearchOrder::Field {
        field,
        direction,
        directories_first,
    } = order
    else {
        return Ordering::Equal;
    };
    let is_file = |hit: &SearchHit| hit.kind != SearchFileKind::Directory;
    let name = |hit: &SearchHit| hit.path.file_name().unwrap().as_bytes().to_vec();
    let folder = |hit: &SearchHit| hit.path.parent().unwrap().as_os_str().as_bytes().to_vec();
    let by_name = name(left).cmp(&name(right));
    let by_field = match field {
        SearchSortField::Name => by_name,
        SearchSortField::Location => folder(left).cmp(&folder(right)).then(by_name),
        SearchSortField::Size => left.size.cmp(&right.size).then(by_name),
        SearchSortField::Kind => {
            // 说不出类型的后缀（太长、没有字母、带别的符号）和没有一样算。
            let suffix = |hit: &SearchHit| {
                let suffix = hit.path.extension().filter(|_| is_file(hit));
                let suffix = suffix.and_then(OsStr::to_str).unwrap_or_default();
                let says_type = suffix.len() <= 10
                    && suffix.chars().all(|letter| letter.is_ascii_alphanumeric())
                    && suffix.chars().any(|letter| letter.is_ascii_alphabetic());
                says_type.then(|| suffix.to_ascii_lowercase())
            };
            (is_file(left), suffix(left))
                .cmp(&(is_file(right), suffix(right)))
                .then(by_name)
        }
        SearchSortField::Modified => left.modified_ms.cmp(&right.modified_ms).then(by_name),
    };
    let by_field = match direction {
        SearchSortDirection::Ascending => by_field,
        SearchSortDirection::Descending => by_field.reverse(),
    };
    match directories_first {
        true => is_file(left).cmp(&is_file(right)).then(by_field),
        false => by_field,
    }
}

#[test]
fn any_query_finds_the_same_in_the_index_and_on_the_disk() {
    let asked = |name: &str| {
        std::env::var(name)
            .ok()
            .map(|given| given.parse::<u64>().expect("整数"))
    };
    let lasting = Duration::from_secs(asked("SEARCH_PARITY_SECONDS").unwrap_or(0));
    let mut seed = asked("SEARCH_PARITY_SEED").unwrap_or(1);
    let started = Instant::now();
    loop {
        let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        let corpus = tempdir().unwrap();
        plant(&mut dice, corpus.path(), 0);
        let database = SearchDatabase::in_memory().unwrap();
        index_directory(&database, corpus.path());
        let mut all = Vec::new();
        everything(corpus.path(), &mut all);
        let folders = all
            .iter()
            .filter(|path| path.is_dir())
            .cloned()
            .chain([corpus.path().to_path_buf()])
            .collect::<Vec<_>>();
        for _ in 0..200 {
            let query = some_query(&mut dice, &all, &folders);
            let index = every_page(&database, &query);
            let disk = scanned(&query);
            let paths = |hits: &[SearchHit]| {
                let mut paths = hits.iter().map(|hit| hit.path.clone()).collect::<Vec<_>>();
                paths.sort();
                paths
            };
            assert_eq!(paths(&index), paths(&disk), "种子 {seed} {query:?}");
            for pair in index.windows(2) {
                let ordering = in_order(&pair[0], &pair[1], query.order);
                assert_ne!(
                    ordering,
                    Ordering::Greater,
                    "种子 {seed} {query:?} {pair:?}"
                );
            }
        }
        seed += 1;
        if started.elapsed() >= lasting {
            break;
        }
    }
}
