//! 局域网位置的文件区：找到的电脑、一台电脑上的共享，一格一个，点一下进去或打开。

use desktop_linux::{NetworkNeighbor, NetworkNeighborhood, NetworkTarget};
use iced::widget::{button, column, container, scrollable};
use iced::{Alignment, Element, Length};

use super::settings_group::card_row_button_style;
use super::{themed_icon, IconTone};
use crate::app::network_neighborhood::{NeighborhoodListing, NetworkNeighborhoodMessage};
use crate::app::FileBrowser;
use crate::formatting::{empty_location, format_middle_ellipsized_text};
use crate::model::{BrowserLocation, Message};
use bennu_preview::panel_text::readable_text;
use bennu_theme::controls::{normal_button, spinner};
use bennu_theme::icons::IconSymbol;

const TILE_WIDTH: f32 = 116.0;
const TILE_ICON_SIZE: f32 = 40.0;
const NAME_MAX_CHARS: usize = 14;

pub(super) fn network_neighborhood_view<'a>(
    browser: &'a FileBrowser,
    place: &'a NetworkNeighborhood,
) -> Element<'a, Message> {
    let content: Element<'a, Message> = match browser.network_neighborhoods.listing(place) {
        None | Some(NeighborhoodListing::Loading) => centered(vec![
            spinner(24.0),
            centered_muted_text(if place.is_whole_network() {
                tr!("Looking for computers...")
            } else {
                tr!("Loading shared folders...")
            }),
        ]),
        Some(NeighborhoodListing::Listed(neighbors)) if neighbors.is_empty() => {
            let mut lines = vec![centered_muted_text(
                empty_location(&BrowserLocation::Network(place.clone())).into_text(),
            )];
            if place.is_whole_network() {
                lines.push(centered_muted_text(tr!(
                    "You can also type smb://computer into a folder's address bar."
                )));
            }
            centered(lines)
        }
        Some(NeighborhoodListing::Listed(neighbors)) => scrollable(
            container(tile_grid(neighbors.iter().map(neighbor_tile).collect()))
                .padding(16)
                .width(Length::Fill),
        )
        .height(Length::Fill)
        .into(),
        Some(NeighborhoodListing::Failed(reason)) => centered(vec![
            centered_muted_text(reason.clone()),
            normal_button(readable_text(tr!("Connect")))
                .on_press(open(NetworkTarget::Neighborhood(place.clone())))
                .into(),
        ]),
    };
    container(content)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn neighbor_tile(neighbor: &NetworkNeighbor) -> Element<'_, Message> {
    let symbol = match neighbor.target {
        NetworkTarget::Neighborhood(_) => IconSymbol::Monitor,
        NetworkTarget::Location(_) => IconSymbol::Folder,
    };
    // 名字是 GVfs 报的电脑名、共享名，不做本地化。
    let body = column![
        themed_icon(symbol, IconTone::Normal, TILE_ICON_SIZE),
        readable_text(format_middle_ellipsized_text(
            &neighbor.name,
            NAME_MAX_CHARS
        )),
    ]
    .spacing(6)
    .align_x(Alignment::Center)
    .width(Length::Fill);
    button(container(body).padding([12, 4]))
        .on_press(open(neighbor.target.clone()))
        .width(Length::Fixed(TILE_WIDTH))
        .padding(0)
        .style(card_row_button_style())
        .into()
}

fn open(target: NetworkTarget) -> Message {
    Message::NetworkNeighborhood(NetworkNeighborhoodMessage::Opened(target))
}

fn centered(lines: Vec<Element<'_, Message>>) -> Element<'_, Message> {
    container(
        iced::widget::Column::with_children(lines)
            .spacing(12)
            .align_x(Alignment::Center)
            .max_width(420),
    )
    .center(Length::Fill)
    .into()
}

/// 窗口多宽就一行排几个。
fn tile_grid(tiles: Vec<Element<'_, Message>>) -> Element<'_, Message> {
    iced::widget::Row::with_children(tiles)
        .spacing(TILE_SPACING)
        .wrap()
        .vertical_spacing(TILE_SPACING)
        .into()
}

const TILE_SPACING: f32 = 4.0;

/// 居中的小号灰字：空状态、读不了的说明。
pub(super) fn centered_muted_text(label: String) -> Element<'static, Message> {
    bennu_preview::panel_text::readable_text(label)
        .size(bennu_theme::typography::CAPTION_SIZE)
        .width(iced::Length::Fill)
        .align_x(iced::alignment::Horizontal::Center)
        .style(|theme: &iced::Theme| iced::widget::text::Style {
            color: Some(crate::appearance::muted_text_color(theme)),
        })
        .into()
}
