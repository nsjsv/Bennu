use chrono::{Duration, TimeZone};
use chrono_tz::America::New_York;

use super::*;
use crate::TagFilter;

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
            SearchEntryTypeRule::Mime(MimePattern::Exact("application/vnd.ms-excel".to_owned())),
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
    let mut presets = SearchFilterPresetState {
        custom_extensions: ".PDF docx".to_owned(),
        ..SearchFilterPresetState::default()
    };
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
    let presets = SearchFilterPresetState {
        custom_extensions: "pd*f".to_owned(),
        ..SearchFilterPresetState::default()
    };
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
    let mut presets = SearchFilterPresetState {
        size_preset: SearchSizePreset::Custom,
        ..SearchFilterPresetState::default()
    };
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

    presets.tags.want(TagFilter {
        name: "工作".to_owned(),
        color: None,
    });
    assert!(presets.searches_without_terms());
}
