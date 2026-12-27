//! 过滤语义矩阵：同一组用例分别经条目事实（本地回退）与索引 SQL 条件判定。

use std::path::{Path, PathBuf};

use crate::database::{EntryStageProgress, IndexedEntryStageState, IndexedFile, SearchDatabase};
use crate::extractor::ExtractionStatus;
use crate::model::{
    MimePattern, SearchEntryTypeRule, SearchFileKind, SearchFilters, SearchQuery, SizeRange,
    TagJoin, TimeRange,
};
use crate::query_state::QueryState;
use crate::text_matching::normalize_search_text;
use file_core::{Tag, TagColor, TagName};
use file_search::filter_semantics::EntryFacts;
use file_search::mime::MimeDatabase;

pub(crate) struct FilterCase {
    pub(crate) label: &'static str,
    pub(crate) filters: SearchFilters,
    pub(crate) display_name: &'static str,
    pub(crate) kind: SearchFileKind,
    pub(crate) mime_type: Option<&'static str>,
    pub(crate) size: u64,
    pub(crate) modified_ms: Option<i64>,
    pub(crate) tags: &'static [&'static str],
    pub(crate) expected: bool,
}

/// 「名字」是灰色，「名字:颜色」带颜色。
fn name_and_color(written: &str) -> (&str, Option<TagColor>) {
    match written.rsplit_once(':') {
        Some((name, color)) => (name, Some(TagColor::parse(color).unwrap())),
        None => (written, None),
    }
}

fn tag_names(written: &[&str]) -> Vec<Tag> {
    written
        .iter()
        .map(|written| {
            let (name, color) = name_and_color(written);
            Tag {
                name: TagName::parse(name).unwrap(),
                color: color.unwrap_or_default(),
            }
        })
        .collect()
}

/// 「名字」哪种颜色都算，「名字:颜色」要同色。
fn required_tags(written: &[&str]) -> SearchFilters {
    tags(written, TagJoin::All, &[])
}

/// 要有的几个怎么并，和不要的。
fn tags(wanted: &[&str], join: TagJoin, unwanted: &[&str]) -> SearchFilters {
    let group = |written: &[&str]| {
        let filter = |written: &&str| {
            let (name, color) = name_and_color(written);
            crate::model::TagFilter {
                name: name.to_owned(),
                color,
            }
        };
        written.iter().map(filter).collect()
    };
    SearchFilters {
        tags: crate::model::TagFilters {
            wanted: group(wanted),
            join,
            unwanted: group(unwanted),
        },
        ..SearchFilters::default()
    }
}

fn tag_case(
    label: &'static str,
    filters: SearchFilters,
    tags: &'static [&'static str],
    expected: bool,
) -> FilterCase {
    FilterCase {
        tags,
        ..case(label, filters, "a", SearchFileKind::File, expected)
    }
}

fn extensions(tokens: &[&str]) -> SearchFilters {
    SearchFilters {
        extensions: tokens.iter().map(|token| (*token).to_owned()).collect(),
        ..SearchFilters::default()
    }
}

fn case(
    label: &'static str,
    filters: SearchFilters,
    display_name: &'static str,
    kind: SearchFileKind,
    expected: bool,
) -> FilterCase {
    FilterCase {
        label,
        filters,
        display_name,
        kind,
        mime_type: None,
        size: 10,
        modified_ms: Some(1_000),
        tags: &[],
        expected,
    }
}

pub(crate) fn filter_cases() -> Vec<FilterCase> {
    let size = |min_bytes, max_bytes| SearchFilters {
        size: Some(SizeRange {
            min_bytes,
            max_bytes,
        }),
        ..SearchFilters::default()
    };
    let modified = |start_ms, end_ms| SearchFilters {
        modified: Some(TimeRange { start_ms, end_ms }),
        ..SearchFilters::default()
    };
    let rules = |rules: Vec<SearchEntryTypeRule>| SearchFilters {
        entry_type_rules: rules,
        ..SearchFilters::default()
    };
    vec![
        case(
            "multi-part suffix",
            extensions(&["tar.gz"]),
            "backup.tar.gz",
            SearchFileKind::File,
            true,
        ),
        case(
            "last part of a multi-part suffix",
            extensions(&["gz"]),
            "backup.tar.gz",
            SearchFileKind::File,
            true,
        ),
        case(
            "suffix needs a dot",
            extensions(&["gz"]),
            "backupgz",
            SearchFileKind::File,
            false,
        ),
        case(
            "suffix ignores case",
            extensions(&["pdf"]),
            "REPORT.PDF",
            SearchFileKind::File,
            true,
        ),
        case(
            "suffix ignores diacritics",
            extensions(&["jpeg"]),
            "photo.JPÉG",
            SearchFileKind::File,
            true,
        ),
        case(
            "directories never match a suffix",
            extensions(&["d"]),
            "conf.d",
            SearchFileKind::Directory,
            false,
        ),
        case(
            "size lower bound is inclusive",
            size(10, Some(11)),
            "a",
            SearchFileKind::File,
            true,
        ),
        case(
            "size upper bound is exclusive",
            size(0, Some(10)),
            "a",
            SearchFileKind::File,
            false,
        ),
        case(
            "directories are never excluded by size",
            size(100, None),
            "folder",
            SearchFileKind::Directory,
            true,
        ),
        case(
            "time range is inclusive",
            modified(1_000, 1_000),
            "a",
            SearchFileKind::File,
            true,
        ),
        case(
            "outside the time range",
            modified(1_001, 2_000),
            "a",
            SearchFileKind::File,
            false,
        ),
        FilterCase {
            mime_type: Some("image/png"),
            ..case(
                "mime prefix",
                rules(vec![SearchEntryTypeRule::Mime(MimePattern::Prefix(
                    "image/".to_owned(),
                ))]),
                "a.png",
                SearchFileKind::File,
                true,
            )
        },
        FilterCase {
            mime_type: Some("text/csv"),
            ..case(
                "a text/* type inherits from text/plain",
                rules(vec![SearchEntryTypeRule::Mime(MimePattern::Inheriting(
                    "text/plain".to_owned(),
                ))]),
                "a.csv",
                SearchFileKind::File,
                true,
            )
        },
        FilterCase {
            mime_type: Some("application/xml"),
            ..case(
                "a parent in the type library makes xml text",
                rules(vec![SearchEntryTypeRule::Mime(MimePattern::Inheriting(
                    "text/plain".to_owned(),
                ))]),
                "a.xml",
                SearchFileKind::File,
                true,
            )
        },
        FilterCase {
            mime_type: Some("image/png"),
            ..case(
                "images are not text",
                rules(vec![SearchEntryTypeRule::Mime(MimePattern::Inheriting(
                    "text/plain".to_owned(),
                ))]),
                "a.png",
                SearchFileKind::File,
                false,
            )
        },
        FilterCase {
            mime_type: Some("application/gzip"),
            ..case(
                "an exact type written as an alias",
                rules(vec![SearchEntryTypeRule::Mime(MimePattern::Exact(
                    "application/x-gzip".to_owned(),
                ))]),
                "a.gz",
                SearchFileKind::File,
                true,
            )
        },
        case(
            "kind rule",
            rules(vec![SearchEntryTypeRule::Kind(SearchFileKind::Directory)]),
            "a",
            SearchFileKind::File,
            false,
        ),
        FilterCase {
            modified_ms: None,
            ..case(
                "missing time never matches a time range",
                modified(0, i64::MAX),
                "a",
                SearchFileKind::File,
                false,
            )
        },
        tag_case(
            "one of the tags is enough",
            tags(&["工作", "发票"], TagJoin::Any, &[]),
            &["发票"],
            true,
        ),
        tag_case(
            "none of the tags is there",
            tags(&["工作", "发票"], TagJoin::Any, &[]),
            &["合同"],
            false,
        ),
        tag_case(
            "an unwanted tag hides the entry, on a lower level too",
            tags(&["工作"], TagJoin::All, &["发票"]),
            &["工作", "发票/2026"],
            false,
        ),
        tag_case(
            "an unwanted color leaves the other colors",
            tags(&[], TagJoin::All, &["工作:red"]),
            &["工作:blue"],
            true,
        ),
        tag_case(
            "an entry without tags has no unwanted ones",
            tags(&[], TagJoin::All, &["工作"]),
            &[],
            true,
        ),
        tag_case(
            "wanted and unwanted tags apply together",
            tags(&["工作", "发票"], TagJoin::Any, &["作废"]),
            &["急", "发票"],
            true,
        ),
        tag_case(
            "one of the tags is not enough when an unwanted one is there",
            tags(&["工作", "发票"], TagJoin::Any, &["作废"]),
            &["工作", "作废"],
            false,
        ),
        FilterCase {
            tags: &["工作", "发票"],
            ..case(
                "every required tag is present",
                required_tags(&["工作", "发票"]),
                "a",
                SearchFileKind::File,
                true,
            )
        },
        FilterCase {
            tags: &["工作"],
            ..case(
                "one required tag is missing",
                required_tags(&["工作", "发票"]),
                "a",
                SearchFileKind::File,
                false,
            )
        },
        FilterCase {
            tags: &["Work"],
            ..case(
                "tags compare without case",
                required_tags(&["work"]),
                "a",
                SearchFileKind::File,
                true,
            )
        },
        FilterCase {
            tags: &["工作室"],
            ..case(
                "a tag is matched whole, not as part of a longer one",
                required_tags(&["工作"]),
                "a",
                SearchFileKind::File,
                false,
            )
        },
        FilterCase {
            tags: &["项目"],
            ..case(
                "folders carry tags too",
                required_tags(&["项目"]),
                "a",
                SearchFileKind::Directory,
                true,
            )
        },
        case(
            "an untagged entry never matches a tag filter",
            required_tags(&["工作"]),
            "a",
            SearchFileKind::File,
            false,
        ),
        FilterCase {
            tags: &["工作:red"],
            ..case(
                "a name alone matches the tag in any color",
                required_tags(&["工作"]),
                "a",
                SearchFileKind::File,
                true,
            )
        },
        FilterCase {
            tags: &["Work:red"],
            ..case(
                "a name with a color matches only that color",
                required_tags(&["work:red"]),
                "a",
                SearchFileKind::File,
                true,
            )
        },
        FilterCase {
            tags: &["工作:red"],
            ..case(
                "the same name in another color is another tag",
                required_tags(&["工作:blue"]),
                "a",
                SearchFileKind::File,
                false,
            )
        },
        FilterCase {
            tags: &["工作"],
            ..case(
                "a tag without a recorded color is gray",
                required_tags(&["工作:gray"]),
                "a",
                SearchFileKind::File,
                true,
            )
        },
        FilterCase {
            tags: &["工作/发票/2026"],
            ..case(
                "a tag is found under every level above it",
                required_tags(&["工作", "工作/发票"]),
                "a",
                SearchFileKind::File,
                true,
            )
        },
        FilterCase {
            tags: &["工作"],
            ..case(
                "a level above does not carry the levels below it",
                required_tags(&["工作/发票"]),
                "a",
                SearchFileKind::File,
                false,
            )
        },
        FilterCase {
            tags: &["工作室/发票"],
            ..case(
                "levels are matched whole, not as part of a longer name",
                required_tags(&["工作"]),
                "a",
                SearchFileKind::File,
                false,
            )
        },
        FilterCase {
            tags: &["工作:red", "工作/发票:blue"],
            ..case(
                "a color applies to the whole branch",
                required_tags(&["工作/发票:red"]),
                "a",
                SearchFileKind::File,
                false,
            )
        },
        FilterCase {
            tags: &["工作/发票:blue"],
            ..case(
                "a color on a level above finds the tags below in that color",
                required_tags(&["工作:blue"]),
                "a",
                SearchFileKind::File,
                true,
            )
        },
        FilterCase {
            tags: &["工作/发票:blue"],
            ..case(
                "a filter written with spaces around levels is the same branch",
                required_tags(&[" 工作 / 发票 "]),
                "a",
                SearchFileKind::File,
                true,
            )
        },
    ]
}

#[test]
fn index_sql_follows_the_same_filter_matrix() {
    for case in filter_cases() {
        let database = SearchDatabase::in_memory().unwrap();
        database
            .upsert_file(&IndexedFile {
                path: Path::new("/tmp").join(case.display_name),
                parent_path: PathBuf::from("/tmp"),
                display_name: case.display_name.to_owned(),
                kind: case.kind,
                size: case.size,
                modified_ms: case.modified_ms,
                accessed_ms: None,
                created_ms: None,
                mime_type: case.mime_type.map(str::to_owned),
                stage_state: IndexedEntryStageState {
                    metadata: EntryStageProgress::Complete,
                    content: EntryStageProgress::Complete,
                },
                content: None,
                extraction_status: ExtractionStatus::Unsupported,
                mtime_ns: None,
                ctime_ns: None,
                tags: tag_names(case.tags),
            })
            .unwrap();
        let mut query = SearchQuery::global(1, "");
        query.filters = case.filters.clone();

        let matched = !database
            .search(&query, &QueryState::default())
            .unwrap()
            .hits
            .is_empty();

        assert_eq!(matched, case.expected, "{}", case.label);
    }
}

#[test]
fn entry_facts_follow_the_filter_matrix() {
    for case in filter_cases() {
        let search_name = normalize_search_text(case.display_name);
        let tags = tag_names(case.tags);
        let entry = EntryFacts {
            search_name: &search_name,
            kind: case.kind,
            mime_type: case.mime_type,
            size: case.size,
            modified_ms: case.modified_ms,
            accessed_ms: None,
            created_ms: None,
            tags: &tags,
        };
        assert_eq!(
            case.filters
                .resolve(&MimeDatabase::system())
                .matches(&entry),
            case.expected,
            "{}",
            case.label
        );
    }
}
