use std::cmp::Ordering;
use std::ops::ControlFlow;
use std::time::{Duration, Instant};

use tokio_util::sync::CancellationToken;

use crate::config::SearchExcludeRules;
use crate::error::{SearchError, SearchResult};
use crate::filesystem::{
    display_name, ensure_not_cancelled, file_time_ms, FilesystemObservation,
    LocalFilesystemBoundary, TraversalDepth, TraversalEvent,
};
use crate::filter_semantics::EntryFacts;
use crate::mime::{type_for_name_only, MimeDatabase};
use crate::model::{
    MatchSource, SearchFileKind, SearchHit, SearchMatchMode, SearchQuery, SearchScope,
};
use crate::similar_names::SimilarNames;
use crate::text_matching::{normalize_search_text, SearchTerms};

/// 头一批够一屏就交，之后隔这么久交一次：扫一棵大树时结果边扫边出，收的一头又不用为零零碎碎的每一小批重排一遍。
const BATCH_WAIT: Duration = Duration::from_millis(100);

/// 名字怎么算对上。
enum NameRule {
    Terms(SearchTerms),
    Regex(regex::Regex),
}

impl NameRule {
    fn matches(&self, name: &str) -> bool {
        match self {
            Self::Terms(terms) => terms.find_name(&normalize_search_text(name)),
            // 正则自行处理大小写折叠，匹配原名。
            Self::Regex(regex) => regex.is_match(name),
        }
    }
}

/// 扫的时候顺带留着的、名字差不多的条目：扫完了一条真对上的都没有才交。
struct SimilarHits {
    names: SimilarNames,
    hits: Vec<SearchHit>,
}

/// 当场遍历目录树找名字对得上的条目，按批交出去，整棵扫完才停（或被取消）：和用户在别的文件管理器里
/// 递归搜一样，结果是全的。要多少由收的一头定：`emit_batch` 回 `Break` 就不再找。
pub fn search_directory_fallback(
    query: &SearchQuery,
    rules: &SearchExcludeRules,
    cancellation: &CancellationToken,
    mut emit_batch: impl FnMut(Vec<SearchHit>) -> ControlFlow<()>,
) -> SearchResult<()> {
    let SearchScope::Directory(root) = &query.scope else {
        return Err(SearchError::InvalidQuery(
            "directory fallback requires a directory scope".to_owned(),
        ));
    };
    if query.cursor.is_some() {
        return Err(SearchError::InvalidQuery(
            "directory fallback does not accept a cursor".to_owned(),
        ));
    }

    ensure_not_cancelled(cancellation)?;
    let boundary = match LocalFilesystemBoundary::observe(root, rules)? {
        FilesystemObservation::Complete(boundary) => boundary,
        FilesystemObservation::Inaccessible { scope } => {
            return Err(SearchError::Inaccessible {
                path: scope,
                source: std::io::Error::from(std::io::ErrorKind::PermissionDenied),
            })
        }
        FilesystemObservation::Missing { scope } => {
            return Err(SearchError::Io {
                path: scope,
                source: std::io::Error::from(std::io::ErrorKind::NotFound),
            })
        }
        FilesystemObservation::PolicyExcluded { scope }
        | FilesystemObservation::DelegatedToNestedRoot { scope } => {
            return Err(SearchError::Io {
                path: scope,
                source: std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "search root is excluded by filesystem policy",
                ),
            })
        }
    };
    let depth = if query.recursive {
        TraversalDepth::Recursive
    } else {
        TraversalDepth::DirectChildren
    };
    let mut walker = match boundary.walk_root(depth, cancellation)? {
        FilesystemObservation::Complete(walker) => walker,
        FilesystemObservation::Inaccessible { scope } => {
            return Err(SearchError::Inaccessible {
                path: scope,
                source: std::io::Error::from(std::io::ErrorKind::PermissionDenied),
            })
        }
        FilesystemObservation::Missing { scope } => {
            return Err(SearchError::Io {
                path: scope,
                source: std::io::Error::from(std::io::ErrorKind::NotFound),
            })
        }
        FilesystemObservation::PolicyExcluded { scope }
        | FilesystemObservation::DelegatedToNestedRoot { scope } => {
            return Err(SearchError::Io {
                path: scope,
                source: std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "search root is excluded by filesystem policy",
                ),
            })
        }
    };
    let terms = SearchTerms::parse(&query.terms);
    let found_by_name = match terms.is_empty() {
        true => MatchSource::Metadata,
        false => MatchSource::Name,
    };
    let mut similar = match query.match_mode {
        SearchMatchMode::PlainOrSimilar => SimilarNames::new(&terms),
        SearchMatchMode::Plain | SearchMatchMode::Regex => None,
    }
    .map(|names| SimilarHits {
        names,
        hits: Vec::new(),
    });
    let name_rule = match query.match_mode {
        SearchMatchMode::Plain | SearchMatchMode::PlainOrSimilar => NameRule::Terms(terms),
        SearchMatchMode::Regex => NameRule::Regex(query.match_mode.name_regex(&query.terms)?),
    };
    let types = MimeDatabase::system();
    let filters = query.filters.resolve(&types);
    let mut enough = query.limit.clamp(1, 200);
    let mut batch = Vec::with_capacity(enough);
    let mut emitted_at = Instant::now();

    loop {
        ensure_not_cancelled(cancellation)?;
        let waited = !batch.is_empty() && emitted_at.elapsed() >= BATCH_WAIT;
        if waited || batch.len() >= enough {
            if emit_batch(std::mem::take(&mut batch)).is_break() {
                return Ok(());
            }
            emitted_at = Instant::now();
            enough = usize::MAX;
        }
        // 名字对不上的文件不看磁盘；目录照样交出来，往下走，名字在下面比。
        let Some(event) = walker.next_event_keeping(|name| {
            let name = name.to_string_lossy();
            name_rule.matches(&name)
                || similar
                    .as_mut()
                    .is_some_and(|similar| similar.names.score(&name).is_some())
        })?
        else {
            break;
        };
        let TraversalEvent::Entry(entry) = event else {
            continue;
        };
        let name = display_name(entry.path());
        let similarity = match (name_rule.matches(&name), similar.as_mut()) {
            (true, _) => None,
            (false, Some(similar)) => match similar.names.score(&name) {
                Some(score) => Some(score),
                None => continue,
            },
            (false, None) => continue,
        };
        let search_name = normalize_search_text(&name);

        let metadata = entry.metadata();
        let modified_ms = file_time_ms(metadata.modified().ok());
        let accessed_ms = file_time_ms(metadata.accessed().ok());
        let created_ms = file_time_ms(metadata.created().ok());
        // 回退扫描不读文件内容，类型只按名字猜。
        let mime_type = if entry.kind() == SearchFileKind::File {
            type_for_name_only(&types, entry.path())
        } else {
            None
        };
        // 标签只给有标签条件时的候选和最后命中的条目读，名字没对上的不读。
        let filter_tags = filters
            .needs_tags()
            .then(|| file_core::read_tags(entry.path()).unwrap_or_default());
        let facts = EntryFacts {
            search_name: &search_name,
            kind: entry.kind(),
            mime_type: mime_type.as_deref(),
            size: metadata.len(),
            modified_ms,
            accessed_ms,
            created_ms,
            tags: filter_tags.as_deref().unwrap_or_default(),
        };
        if !filters.matches(&facts) {
            continue;
        }
        let tags =
            filter_tags.unwrap_or_else(|| file_core::read_tags(entry.path()).unwrap_or_default());

        let hit = SearchHit {
            path: entry.path().to_path_buf(),
            display_name: name,
            kind: entry.kind(),
            size: metadata.len(),
            modified_ms,
            accessed_ms,
            created_ms,
            rank: similarity.map_or(0.0, f64::from),
            snippet: None,
            match_source: match similarity {
                Some(_) => MatchSource::SimilarName,
                None => found_by_name,
            },
            tags,
        };
        match similarity.and(similar.as_mut()) {
            Some(similar) => similar.hits.push(hit),
            None => {
                // 有真对上的，猜的就不要了。
                similar = None;
                batch.push(hit);
            }
        }
    }

    ensure_not_cancelled(cancellation)?;
    if let Some(SimilarHits { mut hits, .. }) = similar {
        hits.sort_by(most_similar_first);
        batch = hits;
    }
    if !batch.is_empty() {
        // 已经扫完了，要不要接着找都一样。
        let _ = emit_batch(batch);
    }
    Ok(())
}

/// 越像越前；一样像的，名字短的（多出来的字少）在前。
fn most_similar_first(left: &SearchHit, right: &SearchHit) -> Ordering {
    right
        .rank
        .total_cmp(&left.rank)
        .then(left.display_name.len().cmp(&right.display_name.len()))
        .then_with(|| left.path.cmp(&right.path))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::ops::ControlFlow;
    use std::path::PathBuf;

    use tempfile::tempdir;
    use tokio_util::sync::CancellationToken;

    use crate::config::SearchExcludeRules;
    use crate::error::SearchError;
    use crate::filesystem::file_time_ms;
    use crate::model::{
        MatchSource, SearchCursor, SearchEntryTypeRule, SearchFileKind, SearchFilters, SearchHit,
        SearchMatchMode, SearchQuery, SearchScope, SearchTextScope, SizeRange, TimeRange,
    };

    use super::search_directory_fallback;

    fn directory_query(root: PathBuf, terms: &str) -> SearchQuery {
        SearchQuery {
            query_id: 1,
            terms: terms.to_owned(),
            text_scope: SearchTextScope::NameAndContent,
            match_mode: SearchMatchMode::Plain,
            scope: SearchScope::Directory(root),
            recursive: true,
            filters: SearchFilters::default(),
            order: crate::model::SearchOrder::Relevance,
            limit: 50,
            cursor: None,
        }
    }

    fn batches_of(query: &SearchQuery) -> Vec<Vec<SearchHit>> {
        let mut batches = Vec::new();
        search_directory_fallback(
            query,
            &SearchExcludeRules::new(Vec::new()),
            &CancellationToken::new(),
            |batch| {
                batches.push(batch);
                ControlFlow::Continue(())
            },
        )
        .unwrap();
        batches
    }

    /// 服务没运行时按标签找：直接读条目的标签；命中都带着自己的标签，没有标签条件时也带。
    #[test]
    fn tag_filters_read_the_entries_own_tags() {
        let content = tempdir().unwrap();
        let invoice = content.path().join("invoice.pdf");
        let folder = content.path().join("Clients");
        fs::write(&invoice, "x").unwrap();
        fs::write(content.path().join("plain.txt"), "y").unwrap();
        fs::create_dir(&folder).unwrap();
        xattr::set(&invoice, file_core::TAGS_ATTRIBUTE, "工作,发票".as_bytes()).unwrap();
        xattr::set(
            &invoice,
            file_core::TAG_COLORS_ATTRIBUTE,
            "工作\tred".as_bytes(),
        )
        .unwrap();
        xattr::set(&folder, file_core::TAGS_ATTRIBUTE, "工作".as_bytes()).unwrap();
        let filter = |name: &str, color| crate::TagFilter {
            name: name.to_owned(),
            color,
        };
        let tag = |name: &str, color| file_core::Tag {
            name: file_core::TagName::parse(name).unwrap(),
            color,
        };
        let run = |query: &SearchQuery| {
            let mut hits: Vec<_> = batches_of(query).into_iter().flatten().collect();
            hits.sort_by(|left, right| left.path.cmp(&right.path));
            hits
        };
        let mut work = directory_query(content.path().to_path_buf(), "");
        work.filters.required_tags = vec![filter("工作", None)];
        let mut both = work.clone();
        both.filters.required_tags.push(filter("发票", None));
        let mut red_work = work.clone();
        red_work.filters.required_tags = vec![filter("工作", Some(file_core::TagColor::Red))];

        let work_hits = run(&work);
        assert_eq!(
            work_hits
                .iter()
                .map(|hit| hit.path.clone())
                .collect::<Vec<_>>(),
            [folder, invoice.clone()]
        );
        let tagged = [
            tag("工作", file_core::TagColor::Red),
            tag("发票", file_core::TagColor::Gray),
        ];
        let both_hits = run(&both);
        assert_eq!(both_hits.len(), 1);
        assert_eq!(both_hits[0].tags, tagged);
        let red_hits = run(&red_work);
        assert_eq!(red_hits.len(), 1, "the folder's 工作 is gray");
        let by_name = run(&directory_query(content.path().to_path_buf(), "invoice"));
        assert_eq!(by_name[0].tags, tagged);
    }

    #[test]
    fn emits_every_name_match_in_bounded_batches() {
        let content = tempdir().unwrap();
        fs::write(content.path().join("Alpha Report 1.txt"), "one").unwrap();
        fs::write(content.path().join("alpha report 2.txt"), "two").unwrap();
        fs::write(content.path().join("alpha notes.txt"), "three").unwrap();
        let mut query = directory_query(content.path().to_path_buf(), "ALPHA report");
        query.limit = 0;
        let batches = batches_of(&query);

        assert_eq!(batches.len(), 2);
        assert!(batches.iter().all(|batch| batch.len() == 1));
        let mut names = batches
            .into_iter()
            .flatten()
            .map(|hit| hit.display_name)
            .collect::<Vec<_>>();
        names.sort();
        assert_eq!(names, vec!["Alpha Report 1.txt", "alpha report 2.txt"]);
    }

    #[test]
    fn chinese_names_are_found_by_pinyin_while_walking() {
        let content = tempdir().unwrap();
        for name in ["下载.txt", "音乐", "report.txt"] {
            fs::write(content.path().join(name), "").unwrap();
        }
        for (terms, expected) in [
            ("xiazai", "下载.txt"),
            ("xz", "下载.txt"),
            ("yinyue", "音乐"),
        ] {
            let hits = batches_of(&directory_query(content.path().to_path_buf(), terms))
                .into_iter()
                .flatten()
                .map(|hit| hit.display_name)
                .collect::<Vec<_>>();
            assert_eq!(hits, [expected], "{terms}");
        }
    }

    #[test]
    fn extension_filters_match_files_case_insensitively_and_skip_directories() {
        let content = tempdir().unwrap();
        fs::write(content.path().join("report.PDF"), "one").unwrap();
        fs::write(content.path().join("notes.md"), "two").unwrap();
        fs::write(content.path().join("photo.jpg"), "three").unwrap();
        fs::create_dir(content.path().join("folder.pdf")).unwrap();
        let mut query = directory_query(content.path().to_path_buf(), "");
        query.filters.extensions = vec!["pdf".to_owned(), "md".to_owned()];
        let batches = batches_of(&query);

        let mut names = batches
            .into_iter()
            .flatten()
            .map(|hit| hit.display_name)
            .collect::<Vec<_>>();
        names.sort();
        assert_eq!(names, vec!["notes.md", "report.PDF"]);
    }

    #[test]
    fn clamps_the_maximum_batch_size_to_two_hundred() {
        let content = tempdir().unwrap();
        for index in 0..201 {
            fs::write(content.path().join(format!("match-{index}.bin")), "match").unwrap();
        }
        let mut query = directory_query(content.path().to_path_buf(), "match");
        query.limit = usize::MAX;
        let batch_lengths: Vec<usize> = batches_of(&query).iter().map(Vec::len).collect();

        assert_eq!(batch_lengths, vec![200, 1]);
    }

    /// 有真对上的就只要它们；一条都没有才给名字差不多的，最像的在前。
    #[test]
    fn similar_names_are_given_only_when_nothing_matches() {
        let content = tempdir().unwrap();
        for name in ["con_fig.txt", "notes.txt", "config", "confg-old.txt"] {
            fs::write(content.path().join(name), "").unwrap();
        }
        let found = |match_mode| {
            let mut query = directory_query(content.path().to_path_buf(), "confg");
            query.match_mode = match_mode;
            let hits = batches_of(&query).into_iter().flatten();
            hits.map(|hit| (hit.display_name, hit.match_source))
                .collect::<Vec<_>>()
        };
        let literal = [("confg-old.txt".to_owned(), MatchSource::Name)];
        assert_eq!(found(SearchMatchMode::PlainOrSimilar), literal);

        fs::remove_file(content.path().join("confg-old.txt")).unwrap();
        assert_eq!(
            found(SearchMatchMode::PlainOrSimilar),
            ["config", "con_fig.txt"].map(|name| (name.to_owned(), MatchSource::SimilarName))
        );
        assert!(found(SearchMatchMode::Plain).is_empty());
    }

    #[test]
    fn regex_mode_matches_names_case_insensitively_and_reports_name_hits() {
        let content = tempdir().unwrap();
        fs::write(content.path().join("Alpha Report 1.txt"), "one").unwrap();
        fs::write(content.path().join("unrelated.txt"), "two").unwrap();
        let mut query = directory_query(content.path().to_path_buf(), "^alpha \\w+ \\d\\.txt$");
        query.match_mode = SearchMatchMode::Regex;
        let batches = batches_of(&query);

        let hits = batches.into_iter().flatten().collect::<Vec<_>>();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].display_name, "Alpha Report 1.txt");
        assert_eq!(hits[0].match_source, MatchSource::Name);
    }

    #[test]
    fn regex_mode_rejects_invalid_patterns_before_traversal() {
        let content = tempdir().unwrap();
        fs::write(content.path().join("note.txt"), "body").unwrap();
        let mut query = directory_query(content.path().to_path_buf(), "foo(");
        query.match_mode = SearchMatchMode::Regex;

        let error = search_directory_fallback(
            &query,
            &SearchExcludeRules::new(Vec::new()),
            &CancellationToken::new(),
            |_| ControlFlow::Continue(()),
        )
        .unwrap_err();

        assert!(matches!(error, SearchError::InvalidQuery(_)));
    }

    #[test]
    fn the_scan_stops_as_soon_as_the_receiver_has_enough() {
        let content = tempdir().unwrap();
        for index in 0..250 {
            fs::write(content.path().join(format!("match-{index}.bin")), "match").unwrap();
        }
        let mut query = directory_query(content.path().to_path_buf(), "match");
        query.limit = 100;
        let mut received = 0;

        search_directory_fallback(
            &query,
            &SearchExcludeRules::new(Vec::new()),
            &CancellationToken::new(),
            |batch| {
                received += batch.len();
                ControlFlow::Break(())
            },
        )
        .unwrap();

        assert_eq!(received, 100);
    }

    /// 头一屏先出来，后面的攒在一起：收的一头每收一批都要重排一遍。
    #[test]
    fn the_first_screenful_comes_early_and_the_rest_comes_together() {
        let content = tempdir().unwrap();
        for index in 0..250 {
            fs::write(content.path().join(format!("match-{index}.bin")), "match").unwrap();
        }
        let mut query = directory_query(content.path().to_path_buf(), "match");
        query.limit = 100;
        let batch_lengths: Vec<usize> = batches_of(&query).iter().map(Vec::len).collect();

        assert_eq!(batch_lengths, vec![100, 150]);
    }

    #[test]
    fn applies_entry_type_or_and_time_filters_without_reading_content() {
        let content = tempdir().unwrap();
        let path = content.path().join("large.txt");
        let pdf_path = content.path().join("large.pdf");
        let directory_path = content.path().join("large-directory.txt");
        fs::write(&path, vec![b'x'; 4096]).unwrap();
        fs::write(&pdf_path, vec![b'y'; 2048]).unwrap();
        fs::create_dir(&directory_path).unwrap();
        let modified_ms = file_time_ms(fs::metadata(&path).unwrap().modified().ok()).unwrap();
        let pdf_modified_ms =
            file_time_ms(fs::metadata(&pdf_path).unwrap().modified().ok()).unwrap();
        let directory_modified_ms =
            file_time_ms(fs::metadata(&directory_path).unwrap().modified().ok()).unwrap();
        let mut query = directory_query(content.path().to_path_buf(), "large");
        query.filters.entry_type_rules = vec![
            SearchEntryTypeRule::Kind(SearchFileKind::Directory),
            SearchEntryTypeRule::Mime(crate::model::MimePattern::Prefix("text/".to_owned())),
            SearchEntryTypeRule::Mime(crate::model::MimePattern::Exact(
                "application/pdf".to_owned(),
            )),
        ];
        query.filters.modified = Some(TimeRange {
            start_ms: modified_ms.min(pdf_modified_ms).min(directory_modified_ms),
            end_ms: modified_ms.max(pdf_modified_ms).max(directory_modified_ms),
        });
        let hits = batches_of(&query).into_iter().flatten();

        let hits_by_path = hits
            .map(|hit| (hit.path.clone(), hit))
            .collect::<std::collections::BTreeMap<_, _>>();
        assert_eq!(hits_by_path.len(), 3);
        assert_eq!(hits_by_path[&path].size, 4096);
        assert_eq!(hits_by_path[&pdf_path].size, 2048);
        assert_eq!(
            hits_by_path[&directory_path].kind,
            SearchFileKind::Directory
        );
        assert!(hits_by_path.values().all(|hit| hit.snippet.is_none()));
    }

    #[test]
    fn fallback_applies_each_common_mime_pattern() {
        let content = tempdir().unwrap();
        let cases = [
            (
                "document.pdf",
                crate::model::MimePattern::Exact("application/pdf".to_owned()),
            ),
            (
                "image.png",
                crate::model::MimePattern::Prefix("image/".to_owned()),
            ),
            (
                "audio.flac",
                crate::model::MimePattern::Prefix("audio/".to_owned()),
            ),
            (
                "video.mp4",
                crate::model::MimePattern::Prefix("video/".to_owned()),
            ),
            (
                "archive.zip",
                crate::model::MimePattern::Exact("application/zip".to_owned()),
            ),
        ];
        for (file_name, _) in &cases {
            fs::write(content.path().join(file_name), "payload").unwrap();
        }

        for (expected_file_name, pattern) in cases {
            let mut query = directory_query(content.path().to_path_buf(), "");
            query.filters.entry_type_rules = vec![SearchEntryTypeRule::Mime(pattern)];
            let hits: Vec<_> = batches_of(&query).into_iter().flatten().collect();

            assert_eq!(hits.len(), 1, "unexpected hits for {expected_file_name}");
            assert_eq!(
                hits[0].path.file_name().and_then(std::ffi::OsStr::to_str),
                Some(expected_file_name)
            );
        }
    }

    #[test]
    fn size_filters_apply_half_open_bounds_and_exempt_directories() {
        let content = tempdir().unwrap();
        fs::write(content.path().join("empty.bin"), "").unwrap();
        fs::write(content.path().join("one.bin"), "x").unwrap();
        fs::write(content.path().join("two.bin"), "xx").unwrap();
        fs::write(content.path().join("three.bin"), "xxx").unwrap();
        fs::write(content.path().join("four.bin"), "xxxx").unwrap();
        fs::create_dir(content.path().join("size-folder")).unwrap();

        let hit_names = |range: SizeRange| {
            let mut query = directory_query(content.path().to_path_buf(), "");
            query.filters.size = Some(range);
            batches_of(&query)
                .into_iter()
                .flatten()
                .map(|hit| hit.display_name)
                .collect::<std::collections::BTreeSet<_>>()
        };

        // [2, 4)：two/three 命中；0、1、4 排除；目录永不被大小条件排除。
        let hits = hit_names(SizeRange {
            min_bytes: 2,
            max_bytes: Some(4),
        });
        assert!(hits.contains("size-folder"));
        assert_eq!(
            hits,
            ["size-folder", "three.bin", "two.bin"]
                .into_iter()
                .map(str::to_owned)
                .collect::<std::collections::BTreeSet<_>>()
        );

        // 无上界：>= 2 的一切文件命中，目录仍豁免（其 metadata 大小不代表语义）。
        let hits = hit_names(SizeRange {
            min_bytes: 2,
            max_bytes: None,
        });
        assert!(hits.contains("size-folder"));
        assert!(hits.contains("four.bin"));
        assert!(!hits.contains("one.bin"));

        // 无下界缺省 0：包含 0 字节文件。
        let hits = hit_names(SizeRange {
            min_bytes: 0,
            max_bytes: Some(1),
        });
        assert!(hits.contains("size-folder"));
        assert!(hits.contains("empty.bin"));
        assert!(!hits.contains("two.bin"));
    }

    fn fallback_names(query: &SearchQuery) -> Vec<String> {
        let hits = batches_of(query).into_iter().flatten();
        let mut names: Vec<_> = hits.map(|hit| hit.display_name).collect();
        names.sort();
        names
    }

    #[test]
    fn names_match_by_any_part_ignoring_case_and_diacritics() {
        let content = tempdir().unwrap();
        for name in [
            "年度报告.pdf",
            "report_2024.pdf",
            "MyReport.docx",
            "Ärger.md",
        ] {
            fs::write(content.path().join(name), "x").unwrap();
        }
        let root = content.path().to_path_buf();

        assert_eq!(
            fallback_names(&directory_query(root.clone(), "报告")),
            ["年度报告.pdf"]
        );
        assert_eq!(
            fallback_names(&directory_query(root.clone(), "repo")),
            ["MyReport.docx", "report_2024.pdf"]
        );
        assert_eq!(
            fallback_names(&directory_query(root, "ARGER")),
            ["Ärger.md"]
        );
    }

    #[test]
    fn multi_part_suffix_filters_match_the_whole_suffix() {
        let content = tempdir().unwrap();
        for name in ["backup.tar.gz", "notes.gz", "archive.tar"] {
            fs::write(content.path().join(name), "x").unwrap();
        }
        let mut query = directory_query(content.path().to_path_buf(), "");
        query.filters.extensions = vec!["tar.gz".to_owned()];

        assert_eq!(fallback_names(&query), ["backup.tar.gz"]);
    }

    #[test]
    fn cancellation_before_and_after_the_first_batch_stops_traversal() {
        let content = tempdir().unwrap();
        for index in 0..4 {
            fs::write(content.path().join(format!("match-{index}.txt")), "match").unwrap();
        }
        let mut query = directory_query(content.path().to_path_buf(), "match");
        query.limit = 1;
        let rules = SearchExcludeRules::new(Vec::new());

        let pre_cancelled = CancellationToken::new();
        pre_cancelled.cancel();
        assert!(matches!(
            search_directory_fallback(
                &query,
                &rules,
                &pre_cancelled,
                |_| ControlFlow::Continue(())
            ),
            Err(SearchError::Cancelled)
        ));

        let cancellation = CancellationToken::new();
        let cancellation_from_batch = cancellation.clone();
        let mut batches = 0;
        let error = search_directory_fallback(&query, &rules, &cancellation, |_| {
            batches += 1;
            cancellation_from_batch.cancel();
            ControlFlow::Continue(())
        })
        .unwrap_err();

        assert!(matches!(error, SearchError::Cancelled));
        assert_eq!(batches, 1);
    }

    #[test]
    fn rejects_global_scope_and_cursor_queries() {
        let rules = SearchExcludeRules::new(Vec::new());
        let cancellation = CancellationToken::new();
        assert!(matches!(
            search_directory_fallback(
                &SearchQuery::global(1, "name"),
                &rules,
                &cancellation,
                |_| ControlFlow::Continue(())
            ),
            Err(SearchError::InvalidQuery(_))
        ));

        let content = tempdir().unwrap();
        let mut query = directory_query(content.path().to_path_buf(), "name");
        query.cursor = Some(SearchCursor::Offset { offset: 1 });
        assert!(matches!(
            search_directory_fallback(&query, &rules, &cancellation, |_| ControlFlow::Continue(())),
            Err(SearchError::InvalidQuery(_))
        ));
    }

    #[test]
    fn missing_root_returns_a_path_aware_io_error() {
        let content = tempdir().unwrap();
        let missing = content.path().join("missing");
        let query = directory_query(missing.clone(), "name");

        let error = search_directory_fallback(
            &query,
            &SearchExcludeRules::new(Vec::new()),
            &CancellationToken::new(),
            |_| ControlFlow::Continue(()),
        )
        .unwrap_err();

        assert!(matches!(error, SearchError::Io { path, .. } if path == missing));
    }
}
