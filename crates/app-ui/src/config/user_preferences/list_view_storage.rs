//! 详细列表的列和排序存进数据库、读回来。

use crate::config::unrecognized_settings::UnrecognizedSettings;
use crate::config::{
    sort_direction_from_config_value, sort_field_from_config_value, StoredListViewColumn,
    StoredUserPreferences,
};
use crate::model::{
    list_column_kind_config_value, list_column_kind_from_config_value, ListColumnConfig,
    ListSortPreference, ListViewPreferences,
};

use super::UserPreferences;

pub(super) fn stored_list_view_columns(
    preferences: &ListViewPreferences,
) -> Vec<StoredListViewColumn> {
    preferences
        .columns()
        .iter()
        .map(|column| StoredListViewColumn {
            kind: list_column_kind_config_value(column.kind).to_owned(),
            width: f64::from(column.width),
            visible: column.visible,
        })
        .collect()
}

pub(super) fn list_view_preferences_from_stored(
    stored: &StoredUserPreferences,
    default: &UserPreferences,
    unrecognized: &mut UnrecognizedSettings,
) -> ListViewPreferences {
    let columns = stored
        .list_view_columns
        .iter()
        .filter_map(|column| {
            let kind = list_column_kind_from_config_value(&column.kind)?;
            Some(ListColumnConfig::new(
                kind,
                column.width as f32,
                column.visible,
            ))
        })
        .collect::<Vec<_>>();
    unrecognized.note_dropped(
        "list_view_columns",
        stored.list_view_columns.len(),
        columns.len(),
    );
    let sort = ListSortPreference {
        field: unrecognized.value_or_default(
            "list_sort_field",
            sort_field_from_config_value(&stored.list_sort_field),
            default.list_view_preferences.sort().field,
        ),
        direction: unrecognized.value_or_default(
            "list_sort_direction",
            sort_direction_from_config_value(&stored.list_sort_direction),
            default.list_view_preferences.sort().direction,
        ),
    };
    ListViewPreferences::new(columns, sort)
}
