use bennu_localization::BYTES_PER_KIB;
use chrono::{DateTime, Datelike, Duration, NaiveDate, TimeZone};
use file_search::{
    normalize_extension_tokens, normalize_size_range, FilterInputError, MimePattern,
    SearchEntryTypeRule, SearchFileKind, SearchFilters, SearchMatchMode, SearchTextScope,
    SizeRange, TagFilter, TimeRange,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SearchEntryTypePreset {
    Spreadsheets,
    Video,
    Images,
    Text,
    Documents,
    Folders,
    Audio,
    Pdf,
    Files,
    Archives,
    Links,
}

impl SearchEntryTypePreset {
    /// 类型下拉里的默认顺序；用户可以在设置里藏掉、调顺序。
    pub(crate) const ALL: [Self; 11] = [
        Self::Spreadsheets,
        Self::Video,
        Self::Images,
        Self::Text,
        Self::Documents,
        Self::Folders,
        Self::Audio,
        Self::Pdf,
        Self::Files,
        Self::Archives,
        Self::Links,
    ];

    pub(crate) fn label(self) -> String {
        match self {
            Self::Spreadsheets => tr!("Spreadsheets"),
            Self::Video => tr!("Video"),
            Self::Images => tr!("Images"),
            Self::Text => tr!("Text"),
            Self::Documents => tr!("Documents"),
            Self::Folders => tr!("Folders"),
            Self::Audio => tr!("Audio"),
            Self::Pdf => "PDF".to_owned(),
            Self::Files => tr!("Files"),
            Self::Archives => tr!("Archives"),
            Self::Links => tr!("Links"),
        }
    }

    fn query_rules(self) -> Vec<SearchEntryTypeRule> {
        let kind = |value| SearchEntryTypeRule::Kind(value);
        let exact = |value: &str| SearchEntryTypeRule::Mime(MimePattern::Exact(value.to_owned()));
        let prefix = |value: &str| SearchEntryTypeRule::Mime(MimePattern::Prefix(value.to_owned()));
        // 文字类：text/plain 和类型库里它的全部子类（csv、xml、json、脚本、各种源码……）。
        let text = || SearchEntryTypeRule::Mime(MimePattern::Inheriting("text/plain".to_owned()));
        match self {
            Self::Spreadsheets => vec![
                exact("application/vnd.ms-excel"),
                exact("application/vnd.oasis.opendocument.spreadsheet"),
                exact("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"),
            ],
            Self::Video => vec![prefix("video/")],
            Self::Images => vec![prefix("image/")],
            Self::Text => vec![text()],
            Self::Documents => std::iter::once(text())
                .chain(
                    file_core::mime::DOCUMENT_TYPES
                        .iter()
                        .map(|mime| exact(mime)),
                )
                .collect(),
            Self::Folders => vec![kind(SearchFileKind::Directory)],
            Self::Audio => vec![prefix("audio/")],
            Self::Pdf => vec![exact("application/pdf")],
            Self::Files => vec![kind(SearchFileKind::File)],
            Self::Archives => file_core::mime::ARCHIVE_TYPES
                .iter()
                .map(|mime| exact(mime))
                .collect(),
            Self::Links => vec![kind(SearchFileKind::Symlink)],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SearchDateField {
    Accessed,
    Modified,
    Created,
}

impl SearchDateField {
    pub(crate) const ALL: [Self; 3] = [Self::Accessed, Self::Modified, Self::Created];

    pub(crate) fn label(self) -> String {
        match self {
            Self::Accessed => tr!("Accessed"),
            Self::Modified => tr!("Modified"),
            Self::Created => tr!("Created"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SearchDatePreset {
    Any,
    Today,
    Yesterday,
    PastSevenDays,
    PastThirtyDays,
    PastYear,
}

impl SearchDatePreset {
    pub(crate) const ALL: [Self; 6] = [
        Self::Any,
        Self::Today,
        Self::Yesterday,
        Self::PastSevenDays,
        Self::PastThirtyDays,
        Self::PastYear,
    ];

    pub(crate) fn label(self) -> String {
        match self {
            Self::Any => tr!("Any time"),
            Self::Today => tr!("Today"),
            Self::Yesterday => tr!("Yesterday"),
            Self::PastSevenDays => tr!("Past 7 days"),
            Self::PastThirtyDays => tr!("Past 30 days"),
            Self::PastYear => tr!("Past year"),
        }
    }
}

/// 大小档位：与资源管理器档位一致，边界语义统一为 `[min, max)`。
/// 档位 → 区间映射只存在于 `range()`，单位 1024 进制。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SearchSizePreset {
    Any,
    Empty,
    Tiny,
    Small,
    Medium,
    Large,
    Huge,
    Gigantic,
    Custom,
}

impl SearchSizePreset {
    pub(crate) const ALL: [Self; 9] = [
        Self::Any,
        Self::Empty,
        Self::Tiny,
        Self::Small,
        Self::Medium,
        Self::Large,
        Self::Huge,
        Self::Gigantic,
        Self::Custom,
    ];

    pub(crate) fn label(self) -> String {
        match self {
            Self::Any => tr!("Any size"),
            Self::Empty => tr!("Empty (0 B)"),
            Self::Tiny => tr!("Tiny (0-16 KiB)"),
            Self::Small => tr!("Small (16 KiB-1 MiB)"),
            Self::Medium => tr!("Medium (1-128 MiB)"),
            Self::Large => tr!("Large (128 MiB-1 GiB)"),
            Self::Huge => tr!("Huge (1-4 GiB)"),
            Self::Gigantic => tr!("Gigantic (>4 GiB)"),
            Self::Custom => tr!("Custom"),
        }
    }

    /// 唯一的档位 → 区间映射；Custom 由查询构造时按输入文本解析，不经此表。
    pub(crate) fn range(self) -> Option<SizeRange> {
        let kib = BYTES_PER_KIB;
        let mib = kib * kib;
        let gib = mib * kib;
        match self {
            Self::Any | Self::Custom => None,
            // 「空」= 仅 size == 0，用 [0, 1) 表达，无特判。
            Self::Empty => Some(SizeRange {
                min_bytes: 0,
                max_bytes: Some(1),
            }),
            Self::Tiny => Some(SizeRange {
                min_bytes: 0,
                max_bytes: Some(16 * kib),
            }),
            Self::Small => Some(SizeRange {
                min_bytes: 16 * kib,
                max_bytes: Some(mib),
            }),
            Self::Medium => Some(SizeRange {
                min_bytes: mib,
                max_bytes: Some(128 * mib),
            }),
            Self::Large => Some(SizeRange {
                min_bytes: 128 * mib,
                max_bytes: Some(gib),
            }),
            Self::Huge => Some(SizeRange {
                min_bytes: gib,
                max_bytes: Some(4 * gib),
            }),
            Self::Gigantic => Some(SizeRange {
                min_bytes: 4 * gib,
                max_bytes: None,
            }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SearchFilterPresetState {
    pub(crate) selected_entry_types: Vec<SearchEntryTypePreset>,
    pub(crate) text_scope: SearchTextScope,
    pub(crate) match_mode: SearchMatchMode,
    pub(crate) date_field: SearchDateField,
    pub(crate) date_preset: SearchDatePreset,
    pub(crate) size_preset: SearchSizePreset,
    pub(crate) custom_extensions: String,
    pub(crate) custom_size_min: String,
    pub(crate) custom_size_max: String,
    /// 都要有的标签（筛选栏的标签按钮、`标签:`、侧栏的标签）。
    pub(crate) required_tags: Vec<TagFilter>,
}

impl Default for SearchFilterPresetState {
    fn default() -> Self {
        Self {
            selected_entry_types: Vec::new(),
            text_scope: SearchTextScope::NameAndContent,
            match_mode: SearchMatchMode::Plain,
            date_field: SearchDateField::Modified,
            date_preset: SearchDatePreset::Any,
            size_preset: SearchSizePreset::Any,
            custom_extensions: String::new(),
            custom_size_min: String::new(),
            custom_size_max: String::new(),
            required_tags: Vec::new(),
        }
    }
}

impl SearchFilterPresetState {
    pub(crate) fn toggle_entry_type(&mut self, entry_type: SearchEntryTypePreset) {
        if let Some(index) = self
            .selected_entry_types
            .iter()
            .position(|selected| *selected == entry_type)
        {
            self.selected_entry_types.remove(index);
        } else {
            self.selected_entry_types.push(entry_type);
        }
    }

    pub(crate) fn entry_type_is_selected(&self, entry_type: SearchEntryTypePreset) -> bool {
        self.selected_entry_types.contains(&entry_type)
    }

    /// 自定义后缀生效：输入能解析出至少一个后缀。
    pub(crate) fn custom_extensions_are_active(&self) -> bool {
        normalize_extension_tokens(&self.custom_extensions).is_ok_and(|tokens| !tokens.is_empty())
    }

    /// 选择档位即切换：离开 Custom 时收起输入行并清空两侧输入（进入时必为空）。
    pub(crate) fn select_size_preset(&mut self, preset: SearchSizePreset) {
        if preset != SearchSizePreset::Custom {
            self.custom_size_min.clear();
            self.custom_size_max.clear();
        }
        self.size_preset = preset;
    }

    /// 空闲态判断用的大小条件意图：Custom 档下任一侧输入非空即算意图。
    /// 不问当前文本能否解析出合法区间——非法输入必须照常进入 query 构造，
    /// 由 `query_filters_at` 的共享解析在 restart 边界 reject（PRD：非法输入
    /// 拒绝提交并显示报错）；若按"可解析"判定，非法输入会静默回落空闲态并
    /// 吞掉报错。两侧全空 = 不限，不算意图，维持无查询空闲态。
    pub(crate) fn custom_size_has_intent(&self) -> bool {
        self.size_preset == SearchSizePreset::Custom
            && (!self.custom_size_min.trim().is_empty() || !self.custom_size_max.trim().is_empty())
    }

    /// 没有搜索词时这些筛选自己就是要找的东西：手写的后缀、手写的大小、要有的标签（侧栏点
    /// 标签就是只按它找）。类型、时间只缩小范围，单靠它们仍是空闲态。搜索页和文件模式的
    /// 超级框都按这一条放行。
    pub(crate) fn searches_without_terms(&self) -> bool {
        self.custom_extensions_are_active()
            || self.custom_size_has_intent()
            || !self.required_tags.is_empty()
    }

    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn is_default(&self) -> bool {
        self == &Self::default()
    }

    pub(crate) fn requires_tag(&self, tag: &TagFilter) -> bool {
        self.required_tags
            .iter()
            .any(|required| same_tag_filter(required, tag))
    }

    pub(crate) fn toggle_required_tag(&mut self, tag: TagFilter) {
        if self.requires_tag(&tag) {
            self.required_tags
                .retain(|required| !same_tag_filter(required, &tag));
        } else {
            self.required_tags.push(tag);
        }
    }

    pub(crate) fn query_filters_at<Tz>(&self, now: DateTime<Tz>) -> Result<SearchFilters, String>
    where
        Tz: TimeZone,
    {
        let mut entry_type_rules = Vec::new();
        for entry_type in &self.selected_entry_types {
            for rule in entry_type.query_rules() {
                if !entry_type_rules.contains(&rule) {
                    entry_type_rules.push(rule);
                }
            }
        }
        let date_range = date_range_at(self.date_preset, now)?;
        let extensions = normalize_extension_tokens(&self.custom_extensions)
            .map_err(filter_input_error_message)?;
        let size = match self.size_preset {
            SearchSizePreset::Custom => {
                normalize_size_range(&self.custom_size_min, &self.custom_size_max)
                    .map_err(filter_input_error_message)?
            }
            preset => preset.range(),
        };
        let (accessed, modified, created) = match (self.date_field, date_range) {
            (_, None) => (None, None, None),
            (SearchDateField::Accessed, range) => (range, None, None),
            (SearchDateField::Modified, range) => (None, range, None),
            (SearchDateField::Created, range) => (None, None, range),
        };
        Ok(SearchFilters {
            entry_type_rules,
            modified,
            accessed,
            created,
            extensions,
            size,
            required_tags: self.required_tags.clone(),
        })
    }
}

/// 名字不分大小写；颜色要一样（「任何颜色」和「红色」是两个筛选）。
pub(crate) fn same_tag_filter(left: &TagFilter, right: &TagFilter) -> bool {
    left.color == right.color && file_core::tag_key(&left.name) == file_core::tag_key(&right.name)
}

fn filter_input_error_message(error: FilterInputError) -> String {
    match error {
        FilterInputError::InvalidSizeRange { min, max } => {
            tr!("Invalid size range: %1 - %2", min, max)
        }
        FilterInputError::Size(error) => error.message(),
        FilterInputError::InvalidExtension(extension) => {
            tr!("Invalid file extension: %1", extension)
        }
        FilterInputError::TooManyExtensions { limit } => {
            tr!("Too many file extensions (limit is %1)", limit)
        }
    }
}

fn date_range_at<Tz>(
    preset: SearchDatePreset,
    now: DateTime<Tz>,
) -> Result<Option<TimeRange>, String>
where
    Tz: TimeZone,
{
    let end_ms = now.timestamp_millis();
    let start_ms = match preset {
        SearchDatePreset::Any => return Ok(None),
        SearchDatePreset::PastSevenDays => (now - Duration::days(7)).timestamp_millis(),
        SearchDatePreset::PastThirtyDays => (now - Duration::days(30)).timestamp_millis(),
        SearchDatePreset::PastYear => (now - Duration::days(365)).timestamp_millis(),
        SearchDatePreset::Today => local_calendar_start(&now, now.date_naive())?,
        SearchDatePreset::Yesterday => {
            let today = now.date_naive();
            let yesterday = today
                .pred_opt()
                .ok_or_else(|| "previous local calendar day is unavailable".to_owned())?;
            let today_start_ms = local_calendar_start(&now, today)?;
            return Ok(Some(TimeRange {
                start_ms: local_calendar_start(&now, yesterday)?,
                end_ms: today_start_ms.saturating_sub(1),
            }));
        }
    };
    Ok(Some(TimeRange { start_ms, end_ms }))
}

fn local_calendar_start<Tz>(now: &DateTime<Tz>, date: NaiveDate) -> Result<i64, String>
where
    Tz: TimeZone,
{
    now.timezone()
        .with_ymd_and_hms(date.year(), date.month(), date.day(), 0, 0, 0)
        .earliest()
        .map(|start| start.timestamp_millis())
        .ok_or_else(|| format!("local calendar boundary is unavailable for {date}"))
}

#[cfg(test)]
mod tests {
    use chrono::{Duration, TimeZone};
    use chrono_tz::America::New_York;

    use super::*;

    #[test]
    fn entry_types_compose_across_kind_and_mime_without_mutating_each_other() {
        let mut presets = SearchFilterPresetState::default();
        presets.toggle_entry_type(SearchEntryTypePreset::Folders);
        presets.toggle_entry_type(SearchEntryTypePreset::Images);
        presets.toggle_entry_type(SearchEntryTypePreset::Pdf);

        let filters = presets
            .query_filters_at(New_York.with_ymd_and_hms(2026, 6, 1, 12, 0, 0).unwrap())
            .unwrap();

        assert!(filters
            .entry_type_rules
            .contains(&SearchEntryTypeRule::Kind(SearchFileKind::Directory)));
        assert!(filters
            .entry_type_rules
            .contains(&SearchEntryTypeRule::Mime(MimePattern::Prefix(
                "image/".to_owned()
            ))));
        assert!(filters
            .entry_type_rules
            .contains(&SearchEntryTypeRule::Mime(MimePattern::Exact(
                "application/pdf".to_owned()
            ))));
        presets.toggle_entry_type(SearchEntryTypePreset::Images);
        assert!(!presets.entry_type_is_selected(SearchEntryTypePreset::Images));
        assert!(presets.entry_type_is_selected(SearchEntryTypePreset::Folders));
    }

    #[test]
    fn overlapping_type_presets_deduplicate_query_rules() {
        let mut presets = SearchFilterPresetState::default();
        for entry_type in [
            SearchEntryTypePreset::Documents,
            SearchEntryTypePreset::Spreadsheets,
            SearchEntryTypePreset::Text,
            SearchEntryTypePreset::Pdf,
        ] {
            presets.toggle_entry_type(entry_type);
        }

        let filters = presets
            .query_filters_at(New_York.with_ymd_and_hms(2026, 6, 1, 12, 0, 0).unwrap())
            .unwrap();

        for expected in [
            SearchEntryTypeRule::Mime(MimePattern::Inheriting("text/plain".to_owned())),
            SearchEntryTypeRule::Mime(MimePattern::Exact("application/pdf".to_owned())),
            SearchEntryTypeRule::Mime(MimePattern::Exact("application/vnd.ms-excel".to_owned())),
        ] {
            assert_eq!(
                filters
                    .entry_type_rules
                    .iter()
                    .filter(|rule| **rule == expected)
                    .count(),
                1
            );
        }
    }

    #[test]
    fn every_entry_type_preset_maps_to_an_expected_query_rule() {
        let cases = [
            (
                SearchEntryTypePreset::Spreadsheets,
                SearchEntryTypeRule::Mime(MimePattern::Exact(
                    "application/vnd.ms-excel".to_owned(),
                )),
            ),
            (
                SearchEntryTypePreset::Video,
                SearchEntryTypeRule::Mime(MimePattern::Prefix("video/".to_owned())),
            ),
            (
                SearchEntryTypePreset::Images,
                SearchEntryTypeRule::Mime(MimePattern::Prefix("image/".to_owned())),
            ),
            (
                SearchEntryTypePreset::Text,
                SearchEntryTypeRule::Mime(MimePattern::Inheriting("text/plain".to_owned())),
            ),
            (
                SearchEntryTypePreset::Documents,
                SearchEntryTypeRule::Mime(MimePattern::Exact("application/pdf".to_owned())),
            ),
            (
                SearchEntryTypePreset::Folders,
                SearchEntryTypeRule::Kind(SearchFileKind::Directory),
            ),
            (
                SearchEntryTypePreset::Audio,
                SearchEntryTypeRule::Mime(MimePattern::Prefix("audio/".to_owned())),
            ),
            (
                SearchEntryTypePreset::Pdf,
                SearchEntryTypeRule::Mime(MimePattern::Exact("application/pdf".to_owned())),
            ),
            (
                SearchEntryTypePreset::Files,
                SearchEntryTypeRule::Kind(SearchFileKind::File),
            ),
            (
                SearchEntryTypePreset::Archives,
                SearchEntryTypeRule::Mime(MimePattern::Exact("application/zip".to_owned())),
            ),
            (
                SearchEntryTypePreset::Archives,
                SearchEntryTypeRule::Mime(MimePattern::Exact(
                    "application/x-compressed-tar".to_owned(),
                )),
            ),
            (
                SearchEntryTypePreset::Links,
                SearchEntryTypeRule::Kind(SearchFileKind::Symlink),
            ),
        ];

        for (preset, expected_rule) in cases {
            assert!(preset.query_rules().contains(&expected_rule), "{preset:?}");
        }
    }

    #[test]
    fn selected_date_field_is_the_only_time_constraint() {
        let now = New_York.with_ymd_and_hms(2026, 6, 1, 12, 0, 0).unwrap();
        for date_field in SearchDateField::ALL {
            let presets = SearchFilterPresetState {
                date_field,
                date_preset: SearchDatePreset::Today,
                ..SearchFilterPresetState::default()
            };
            let filters = presets.query_filters_at(now).unwrap();

            assert_eq!(
                filters.accessed.is_some(),
                date_field == SearchDateField::Accessed
            );
            assert_eq!(
                filters.modified.is_some(),
                date_field == SearchDateField::Modified
            );
            assert_eq!(
                filters.created.is_some(),
                date_field == SearchDateField::Created
            );
        }
    }

    #[test]
    fn reset_restores_one_default_query_state() {
        let mut presets = SearchFilterPresetState {
            selected_entry_types: vec![SearchEntryTypePreset::Folders],
            text_scope: SearchTextScope::NameOnly,
            match_mode: SearchMatchMode::Regex,
            date_field: SearchDateField::Created,
            date_preset: SearchDatePreset::PastYear,
            custom_extensions: ".PDF".to_owned(),
            ..SearchFilterPresetState::default()
        };

        presets.reset();

        assert!(presets.is_default());
        let filters = presets
            .query_filters_at(New_York.with_ymd_and_hms(2026, 6, 1, 12, 0, 0).unwrap())
            .unwrap();
        assert!(filters.entry_type_rules.is_empty());
        assert!(filters.modified.is_none());
        assert!(filters.accessed.is_none());
        assert!(filters.created.is_none());
    }

    #[test]
    fn today_uses_local_midnight_across_a_dst_transition() {
        let now = New_York.with_ymd_and_hms(2026, 3, 8, 12, 0, 0).unwrap();
        let range = date_range_at(SearchDatePreset::Today, now)
            .unwrap()
            .unwrap();

        assert_eq!(
            range.end_ms - range.start_ms,
            Duration::hours(11).num_milliseconds()
        );
    }

    #[test]
    fn yesterday_uses_the_complete_local_calendar_day_across_dst() {
        let now = New_York.with_ymd_and_hms(2026, 3, 9, 12, 0, 0).unwrap();
        let expected_start = New_York.with_ymd_and_hms(2026, 3, 8, 0, 0, 0).unwrap();
        let expected_end = New_York
            .with_ymd_and_hms(2026, 3, 9, 0, 0, 0)
            .unwrap()
            .timestamp_millis()
            - 1;
        let range = date_range_at(SearchDatePreset::Yesterday, now)
            .unwrap()
            .unwrap();

        assert_eq!(range.start_ms, expected_start.timestamp_millis());
        assert_eq!(range.end_ms, expected_end);
    }

    #[test]
    fn rolling_presets_use_fixed_elapsed_duration_across_dst() {
        let now = New_York.with_ymd_and_hms(2026, 3, 10, 12, 0, 0).unwrap();
        for (preset, days) in [
            (SearchDatePreset::PastSevenDays, 7),
            (SearchDatePreset::PastThirtyDays, 30),
            (SearchDatePreset::PastYear, 365),
        ] {
            let range = date_range_at(preset, now).unwrap().unwrap();
            assert_eq!(
                range.end_ms - range.start_ms,
                Duration::days(days).num_milliseconds()
            );
        }
    }

    #[test]
    fn custom_extensions_flow_into_query_filters_and_clearing_them_restores_the_default() {
        let mut presets = SearchFilterPresetState::default();
        presets.custom_extensions = ".PDF docx".to_owned();
        assert!(presets.custom_extensions_are_active());

        let filters = presets
            .query_filters_at(New_York.with_ymd_and_hms(2026, 6, 1, 12, 0, 0).unwrap())
            .unwrap();
        assert_eq!(
            filters.extensions,
            vec!["pdf".to_owned(), "docx".to_owned()]
        );

        presets.custom_extensions.clear();
        assert!(!presets.custom_extensions_are_active());
        assert!(presets.is_default());
    }

    #[test]
    fn invalid_custom_extensions_reject_the_query_filters() {
        let mut presets = SearchFilterPresetState::default();
        presets.custom_extensions = "pd*f".to_owned();
        assert!(!presets.custom_extensions_are_active());
        assert!(presets
            .query_filters_at(New_York.with_ymd_and_hms(2026, 6, 1, 12, 0, 0).unwrap())
            .is_err());
    }

    #[test]
    fn size_presets_map_to_half_open_resource_manager_bounds() {
        let kib = BYTES_PER_KIB;
        let mib = kib * kib;
        let gib = mib * kib;
        let expected = [
            (SearchSizePreset::Any, None),
            (
                SearchSizePreset::Empty,
                Some(SizeRange {
                    min_bytes: 0,
                    max_bytes: Some(1),
                }),
            ),
            (
                SearchSizePreset::Tiny,
                Some(SizeRange {
                    min_bytes: 0,
                    max_bytes: Some(16 * kib),
                }),
            ),
            (
                SearchSizePreset::Small,
                Some(SizeRange {
                    min_bytes: 16 * kib,
                    max_bytes: Some(mib),
                }),
            ),
            (
                SearchSizePreset::Medium,
                Some(SizeRange {
                    min_bytes: mib,
                    max_bytes: Some(128 * mib),
                }),
            ),
            (
                SearchSizePreset::Large,
                Some(SizeRange {
                    min_bytes: 128 * mib,
                    max_bytes: Some(gib),
                }),
            ),
            (
                SearchSizePreset::Huge,
                Some(SizeRange {
                    min_bytes: gib,
                    max_bytes: Some(4 * gib),
                }),
            ),
            (
                SearchSizePreset::Gigantic,
                Some(SizeRange {
                    min_bytes: 4 * gib,
                    max_bytes: None,
                }),
            ),
        ];
        for (preset, range) in expected {
            assert_eq!(preset.range(), range, "{preset:?}");
            // 档位直接写入查询过滤器（Custom 除外）。
            let presets = SearchFilterPresetState {
                size_preset: preset,
                ..SearchFilterPresetState::default()
            };
            let filters = presets
                .query_filters_at(New_York.with_ymd_and_hms(2026, 6, 1, 12, 0, 0).unwrap())
                .unwrap();
            assert_eq!(filters.size, range, "{preset:?}");
        }
    }

    #[test]
    fn custom_size_requires_custom_preset_and_parses_both_sides() {
        let mut presets = SearchFilterPresetState::default();
        presets.size_preset = SearchSizePreset::Custom;
        // 全空 = 不限：不算意图，维持空闲态，查询不带大小条件。
        assert!(!presets.custom_size_has_intent());
        let filters = presets
            .query_filters_at(New_York.with_ymd_and_hms(2026, 6, 1, 12, 0, 0).unwrap())
            .unwrap();
        assert!(filters.size.is_none());

        // 任一侧有输入即构成意图，可解析时写入归一化区间。
        presets.custom_size_min = "16kb".to_owned();
        assert!(presets.custom_size_has_intent());
        let filters = presets
            .query_filters_at(New_York.with_ymd_and_hms(2026, 6, 1, 12, 0, 0).unwrap())
            .unwrap();
        assert_eq!(
            filters.size,
            Some(SizeRange {
                min_bytes: 16 * BYTES_PER_KIB,
                max_bytes: None,
            })
        );

        // 非法输入（最小值大于最大值、未知单位）沿 reject 路径拒绝；
        // 意图仍在，保证 restart 不静默回落空闲态、报错可见。
        presets.custom_size_max = "1kb".to_owned();
        assert!(presets.custom_size_has_intent());
        assert!(presets
            .query_filters_at(New_York.with_ymd_and_hms(2026, 6, 1, 12, 0, 0).unwrap())
            .is_err());
        presets.custom_size_min = "5 XB".to_owned();
        presets.custom_size_max = String::new();
        assert!(presets.custom_size_has_intent());
        assert!(presets
            .query_filters_at(New_York.with_ymd_and_hms(2026, 6, 1, 12, 0, 0).unwrap())
            .is_err());
    }

    #[test]
    fn leaving_custom_size_preset_clears_inputs_and_reset_restores_any() {
        let mut presets = SearchFilterPresetState {
            size_preset: SearchSizePreset::Custom,
            custom_size_min: "1MB".to_owned(),
            custom_size_max: "2GB".to_owned(),
            ..SearchFilterPresetState::default()
        };
        assert!(presets.custom_size_has_intent());

        // 从 Custom 切走：清空两侧输入并回到普通档位。
        presets.select_size_preset(SearchSizePreset::Medium);
        assert!(presets.custom_size_min.is_empty());
        assert!(presets.custom_size_max.is_empty());
        assert_eq!(presets.size_preset, SearchSizePreset::Medium);
        assert!(!presets.custom_size_has_intent());

        // 切到 Custom：输入行保持为空（展开即空）。
        presets.select_size_preset(SearchSizePreset::Custom);
        assert!(presets.custom_size_min.is_empty());
        assert!(presets.custom_size_max.is_empty());
        assert!(!presets.custom_size_has_intent());

        // reset 恢复任意大小并清空输入。
        presets.custom_size_min = "1MB".to_owned();
        presets.reset();
        assert!(presets.is_default());
        assert_eq!(presets.size_preset, SearchSizePreset::Any);
    }

    #[test]
    fn a_required_tag_searches_without_terms_but_type_and_time_do_not() {
        let mut presets = SearchFilterPresetState::default();
        presets.toggle_entry_type(SearchEntryTypePreset::Images);
        presets.date_preset = SearchDatePreset::Today;
        assert!(!presets.searches_without_terms());

        presets.required_tags = vec![TagFilter {
            name: "工作".to_owned(),
            color: None,
        }];
        assert!(presets.searches_without_terms());
    }
}
