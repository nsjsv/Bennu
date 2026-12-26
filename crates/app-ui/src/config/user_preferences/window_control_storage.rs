//! 标题栏按钮的位置存进数据库、读回来。

use crate::config::unrecognized_settings::UnrecognizedSettings;
use crate::config::{StoredUserPreferences, StoredWindowControlPlacement};
use crate::model::{
    WindowControlKind, WindowControlPlacement, WindowControlSide, WindowControlVisibility,
    WindowControlsConfig,
};

use super::UserPreferences;

pub(super) fn window_controls_from_stored(
    stored: &StoredUserPreferences,
    default: &UserPreferences,
    unrecognized: &mut UnrecognizedSettings,
) -> WindowControlsConfig {
    let placements = stored
        .window_controls
        .iter()
        .filter_map(|placement| {
            let kind = WindowControlKind::from_config_value(&placement.kind)?;
            let side = unrecognized.value_or_default(
                "window_controls",
                WindowControlSide::from_config_value(&placement.side),
                default.window_controls.placement(kind).side(),
            );
            Some(WindowControlPlacement::new(
                kind,
                side,
                WindowControlVisibility::from(placement.visible),
            ))
        })
        .collect::<Vec<_>>();
    unrecognized.note_dropped(
        "window_controls",
        stored.window_controls.len(),
        placements.len(),
    );
    WindowControlsConfig::from_partial_placements(placements)
}

pub(super) fn stored_window_controls(
    window_controls: &WindowControlsConfig,
) -> Vec<StoredWindowControlPlacement> {
    window_controls
        .placements()
        .iter()
        .map(|placement| StoredWindowControlPlacement {
            kind: placement.kind().config_value().to_owned(),
            side: placement.side().config_value().to_owned(),
            visible: placement.visibility().is_visible(),
        })
        .collect()
}
