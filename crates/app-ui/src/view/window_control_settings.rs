use iced::widget::{button, container, row, Column};
use iced::{Alignment, Element, Length};

use crate::app::FileBrowser;
use crate::appearance::muted_text_color;
use crate::model::{
    Message, WindowControlKind, WindowControlMoveDirection, WindowControlPlacement,
    WindowControlSide,
};
use bennu_preview::panel_text::readable_text;
use bennu_theme::icons::IconSymbol;

use super::settings_group::{card_row_button_style, custom_row, wide_control_row, SettingsRow};
use super::{themed_icon, IconTone};
use bennu_theme::controls::icon_button_style;
use bennu_theme::controls::normal_button;
use bennu_theme::controls::switch;
use bennu_theme::controls::{segmented_choice, SegmentedChoice};
use bennu_theme::typography::CAPTION_SIZE;

const WINDOW_CONTROL_VISIBILITY_WIDTH: f32 = 126.0;
const WINDOW_CONTROL_ARROW_ICON_SIZE: f32 = 12.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WindowControlVisibilityControl {
    Toggle { visible: bool },
    AlwaysVisible,
}

/// 每个窗口按钮一行，左侧的在前、右侧的在后；最后一行是恢复默认。
/// 每行自己带“左侧 | 右侧”，所以不再分组加小标题。
pub(super) fn window_control_rows(browser: &FileBrowser) -> Vec<SettingsRow<'static>> {
    let mut rows = Vec::new();
    for side in WindowControlSide::ALL {
        let placements = browser
            .user_config()
            .window_controls
            .placements_on(side)
            .collect::<Vec<_>>();
        let last_index = placements.len().saturating_sub(1);
        rows.extend(
            placements
                .into_iter()
                .enumerate()
                // 箭头只在同一侧里挪；一侧的头尾不画箭头，免得点了没反应。
                .map(|(index, placement)| {
                    window_control_row(placement, index > 0, index < last_index)
                }),
        );
    }
    rows.push(custom_row(
        normal_button(readable_text(tr!("Restore defaults")))
            .on_press(Message::WindowControlsReset),
    ));
    rows
}

fn window_control_row(
    placement: WindowControlPlacement,
    can_move_up: bool,
    can_move_down: bool,
) -> SettingsRow<'static> {
    let kind = placement.kind();
    wide_control_row(
        row![
            reorder_arrows(kind, can_move_up, can_move_down),
            readable_text(kind.label()),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        None,
        row![visibility_control(placement), side_selector(placement)]
            .spacing(8)
            .align_y(Alignment::Center),
    )
}

fn reorder_arrows(
    kind: WindowControlKind,
    can_move_up: bool,
    can_move_down: bool,
) -> Element<'static, Message> {
    let mut arrows = Column::new().spacing(1);
    if can_move_up {
        arrows = arrows.push(reorder_arrow_button(
            kind,
            WindowControlMoveDirection::Up,
            IconSymbol::ArrowUp,
        ));
    }
    if can_move_down {
        arrows = arrows.push(reorder_arrow_button(
            kind,
            WindowControlMoveDirection::Down,
            IconSymbol::ArrowDown,
        ));
    }
    arrows.into()
}

fn reorder_arrow_button(
    kind: WindowControlKind,
    direction: WindowControlMoveDirection,
    symbol: IconSymbol,
) -> Element<'static, Message> {
    button(
        container(themed_icon(
            symbol,
            IconTone::Normal,
            WINDOW_CONTROL_ARROW_ICON_SIZE,
        ))
        .padding(1)
        .center_x(Length::Shrink)
        .center_y(Length::Shrink),
    )
    // 上下两个箭头叠在一行里：去掉按钮自带的 5px 内边距，两个加起来 2 × (12 + 2) + 1 = 29px，
    // 和单行设置行差不多高。
    .padding(0)
    .on_press(Message::WindowControlMoveRequested(kind, direction))
    .style(icon_button_style)
    .into()
}

fn visibility_control(placement: WindowControlPlacement) -> Element<'static, Message> {
    match window_control_visibility_control(placement) {
        WindowControlVisibilityControl::AlwaysVisible => container(
            readable_text(tr!("Always visible"))
                .size(CAPTION_SIZE)
                .style(|theme: &iced::Theme| iced::widget::text::Style {
                    color: Some(muted_text_color(theme)),
                }),
        )
        .center_x(Length::Fixed(WINDOW_CONTROL_VISIBILITY_WIDTH))
        .into(),
        WindowControlVisibilityControl::Toggle { visible } => {
            let content = row![
                readable_text(tr!("Show"))
                    .size(CAPTION_SIZE)
                    .width(Length::Fill),
                switch(visible),
            ]
            .spacing(6)
            .align_y(Alignment::Center);
            button(container(content).padding([3, 6]).width(Length::Fill))
                .on_press(Message::WindowControlVisibilityToggled(placement.kind()))
                .width(Length::Fixed(WINDOW_CONTROL_VISIBILITY_WIDTH))
                .style(card_row_button_style())
                .into()
        }
    }
}

fn window_control_visibility_control(
    placement: WindowControlPlacement,
) -> WindowControlVisibilityControl {
    if placement.kind() == WindowControlKind::Close {
        WindowControlVisibilityControl::AlwaysVisible
    } else {
        WindowControlVisibilityControl::Toggle {
            visible: placement.visibility().is_visible(),
        }
    }
}

fn side_selector(placement: WindowControlPlacement) -> Element<'static, Message> {
    segmented_choice(
        WindowControlSide::ALL
            .into_iter()
            .map(|side| SegmentedChoice {
                label: side.label(),
                selected: side == placement.side(),
                message: Some(Message::WindowControlSideSelected(placement.kind(), side)),
                tooltip: None,
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::WindowControlsConfig;

    #[test]
    fn default_rows_use_two_toggles_and_an_always_visible_close_control() {
        let config = WindowControlsConfig::default();
        let presentations = config
            .placements()
            .iter()
            .copied()
            .map(window_control_visibility_control)
            .collect::<Vec<_>>();

        assert_eq!(
            presentations,
            vec![
                WindowControlVisibilityControl::Toggle { visible: true },
                WindowControlVisibilityControl::Toggle { visible: true },
                WindowControlVisibilityControl::AlwaysVisible,
            ]
        );
    }
}
