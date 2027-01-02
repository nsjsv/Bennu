//! 局域网位置的文件区：找到的电脑、一台电脑上的共享，一格一个，点一下进去或打开。名字是 GVfs 报的，不翻译。

use bennu_theme::icons::IconSymbol;
use desktop_linux::{NetworkNeighbor, NetworkNeighborhood, NetworkTarget};
use tondo_ui::{
    blank, blank_line, button, column, container, fill, icon, item, progress_ring, scroll, text,
    wrap, Align, Element, Tone,
};

use super::MainShell;
use crate::app::network_neighborhood::{NeighborhoodListing, NetworkNeighborhoodMessage};
use crate::formatting::{empty_location, format_middle_ellipsized_text};
use crate::model::{BrowserLocation, Message};

const TILE_WIDTH: f32 = 116.0;
const TILE_ICON: f32 = 40.0;
const NAME_MAX_CHARS: usize = 14;

pub(super) fn neighborhood(shell: &MainShell, place: &NetworkNeighborhood) -> Element<MainShell> {
    match shell.browser.network_neighborhoods.listing(place) {
        None | Some(NeighborhoodListing::Loading) => centered(vec![
            progress_ring(None).into(),
            muted(match place.is_whole_network() {
                true => tr!("Looking for computers..."),
                false => tr!("Loading shared folders..."),
            }),
        ]),
        Some(NeighborhoodListing::Listed(neighbors)) if neighbors.is_empty() => {
            let why = empty_location(&BrowserLocation::Network(place.clone())).into_text();
            let also = place.is_whole_network().then(|| {
                blank_line(tr!(
                    "You can also type smb://computer into a folder's address bar."
                ))
            });
            blank(network(shell), why, also.into_iter().collect())
        }
        Some(NeighborhoodListing::Listed(neighbors)) => scroll(
            container(wrap(neighbors.iter().map(|each| tile(shell, each)).collect()).gap(4.0))
                .padding(16)
                .width(fill()),
        )
        .into(),
        Some(NeighborhoodListing::Failed(reason)) => {
            let retry = NetworkTarget::Neighborhood(place.clone());
            let connect = button(tr!("Connect"))
                .on_press(move |shell: &mut MainShell| shell.dispatch(opened(retry.clone())));
            blank(network(shell), reason.clone(), vec![connect.into()])
        }
    }
}

fn network(shell: &MainShell) -> tondo_ui::Icon {
    shell.pictures.symbol(IconSymbol::Network)
}

fn tile(shell: &MainShell, neighbor: &NetworkNeighbor) -> Element<MainShell> {
    let symbol = match neighbor.target {
        NetworkTarget::Neighborhood(_) => IconSymbol::Monitor,
        NetworkTarget::Location(_) => IconSymbol::Folder,
    };
    let target = neighbor.target.clone();
    item(
        column![
            icon(shell.pictures.symbol(symbol)).size(TILE_ICON),
            text(format_middle_ellipsized_text(
                &neighbor.name,
                NAME_MAX_CHARS
            )),
        ]
        .gap(6.0)
        .align(Align::Center)
        .padding(12)
        .width(TILE_WIDTH),
    )
    .on_press(move |shell: &mut MainShell| shell.dispatch(opened(target.clone())))
    .into()
}

fn opened(target: NetworkTarget) -> Message {
    Message::NetworkNeighborhood(NetworkNeighborhoodMessage::Opened(target))
}

fn centered(lines: Vec<Element<MainShell>>) -> Element<MainShell> {
    container(column(lines).gap(12.0).align(Align::Center))
        .center()
        .width(fill())
        .height(fill())
        .into()
}

fn muted(line: String) -> Element<MainShell> {
    text(line).tone(Tone::Muted).into()
}
