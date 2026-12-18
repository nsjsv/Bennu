//! 局域网位置：文件区里像文件夹一样看整个局域网里的电脑、一台电脑上的共享。
//!
//! 标签只记在看哪一处（`BrowserLocation::Network`）；列出来的内容按处存在这里，几个标签看
//! 同一处时共用。显示着的每一处有一个订阅：先列一次，GVfs 报变化（发现了新电脑）再列。进入
//! 一处、刷新时换一代订阅重新列，和重读文件夹一样。

use std::collections::{HashMap, HashSet};

use crate::subscription::Subscription;
use desktop_linux::{NetworkNeighbor, NetworkNeighborhood, NetworkTarget};

use super::runtime::network_neighborhood_subscription;
use super::FileBrowser;
use crate::model::{BrowserLocation, Message, NavigationMode};
use crate::task::Task;

#[derive(Debug, Clone)]
pub(crate) enum NetworkNeighborhoodMessage {
    /// 某一代订阅列出来的结果；失败时是给用户看的原因。
    Listed(
        NetworkNeighborhood,
        u64,
        Result<Vec<NetworkNeighbor>, String>,
    ),
    /// 侧栏「局域网」、地址栏里点了一处。
    Shown(NetworkNeighborhood),
    /// 点了一台电脑、一个共享，或「连接」：要登录时问用户，连上再进去、打开。
    Opened(NetworkTarget),
}

#[derive(Debug, Clone)]
pub(crate) enum NeighborhoodListing {
    Loading,
    Listed(Vec<NetworkNeighbor>),
    Failed(String),
}

#[derive(Debug, Default)]
pub(crate) struct NetworkNeighborhoods {
    /// 处 → (第几代订阅, 列出来的)。没有的处按第 0 代、正在列算。
    listings: HashMap<NetworkNeighborhood, (u64, NeighborhoodListing)>,
    generations: u64,
}

impl NetworkNeighborhoods {
    pub(crate) fn listing(&self, place: &NetworkNeighborhood) -> Option<&NeighborhoodListing> {
        self.listings.get(place).map(|(_, listing)| listing)
    }

    /// 换一代：旧订阅停掉，它迟到的结果不认。
    pub(super) fn relist(&mut self, place: &NetworkNeighborhood) {
        self.generations += 1;
        self.listings.insert(
            place.clone(),
            (self.generations, NeighborhoodListing::Loading),
        );
    }

    fn generation(&self, place: &NetworkNeighborhood) -> u64 {
        self.listings.get(place).map_or(0, |(generation, _)| *generation)
    }

    /// 收下当前这一代的结果；没有标签再看的处顺手丢掉。
    fn accept(
        &mut self,
        place: NetworkNeighborhood,
        generation: u64,
        listing: NeighborhoodListing,
        shown: &HashSet<&NetworkNeighborhood>,
    ) {
        self.listings.retain(|place, _| shown.contains(place));
        if generation == self.generation(&place) && shown.contains(&place) {
            self.listings.insert(place, (generation, listing));
        }
    }
}

/// 界面上怎么叫这一处：电脑名（列出来时 GVfs 给的，没有就是地址里的），整个局域网叫
/// 「局域网」。
pub(crate) fn neighborhood_label(place: &NetworkNeighborhood) -> String {
    place
        .name()
        .map(ToOwned::to_owned)
        .or_else(|| place.host())
        .unwrap_or_else(|| tr!("Local Network"))
}

impl FileBrowser {
    pub(super) fn handle_network_neighborhood_message(
        &mut self,
        message: NetworkNeighborhoodMessage,
    ) -> Task<Message> {
        match message {
            NetworkNeighborhoodMessage::Listed(place, generation, listed) => {
                let listing = match listed {
                    Ok(neighbors) => NeighborhoodListing::Listed(neighbors),
                    Err(reason) => NeighborhoodListing::Failed(reason),
                };
                let tabs = self.panes.iter().flat_map(|pane| pane.tabs.iter());
                let shown = tabs
                    .filter_map(|tab| tab.location.network_neighborhood())
                    .collect::<HashSet<_>>();
                self.network_neighborhoods
                    .accept(place, generation, listing, &shown);
                Task::none()
            }
            NetworkNeighborhoodMessage::Shown(place) => {
                self.show_network_neighborhood(place, NavigationMode::RecordHistory)
            }
            NetworkNeighborhoodMessage::Opened(target) => self.open_network_address(target),
        }
    }

    /// 活动标签去看局域网里的一处（已经在看就重列一次）。
    pub(super) fn show_network_neighborhood(
        &mut self,
        place: NetworkNeighborhood,
        mode: NavigationMode,
    ) -> Task<Message> {
        self.network_neighborhoods.relist(&place);
        let location = BrowserLocation::Network(place);
        if self.tab().location == location {
            return Task::none();
        }
        self.enter_location(location, mode)
    }

    /// 各窗格正显示着的每一处一个订阅；后台标签切过来时再列。
    pub(super) fn network_neighborhood_subscriptions(&self) -> Vec<Subscription<Message>> {
        let mut places = Vec::new();
        for pane in &self.panes {
            if let Some(place) = pane.tab().location.network_neighborhood() {
                if !places.contains(&place) {
                    places.push(place);
                }
            }
        }
        places
            .into_iter()
            .map(|place| {
                network_neighborhood_subscription(
                    place.clone(),
                    self.network_neighborhoods.generation(place),
                )
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_current_generation_of_a_shown_place_is_kept() {
        let nas = NetworkNeighborhood::parse("smb://nas").unwrap();
        let whole = NetworkNeighborhood::whole_network();
        let mut neighborhoods = NetworkNeighborhoods::default();
        let shown = HashSet::from([&nas]);

        // 从没换过代（会话恢复的标签）：第 0 代的结果就是现在的。
        neighborhoods.accept(nas.clone(), 0, NeighborhoodListing::Listed(Vec::new()), &shown);
        assert!(matches!(
            neighborhoods.listing(&nas),
            Some(NeighborhoodListing::Listed(_))
        ));

        neighborhoods.relist(&nas);
        assert!(matches!(
            neighborhoods.listing(&nas),
            Some(NeighborhoodListing::Loading)
        ));
        let current = neighborhoods.generation(&nas);
        neighborhoods.accept(
            nas.clone(),
            current - 1,
            NeighborhoodListing::Failed("late".to_owned()),
            &shown,
        );
        assert!(matches!(
            neighborhoods.listing(&nas),
            Some(NeighborhoodListing::Loading)
        ));

        // 没有标签在看的处不留。
        neighborhoods.relist(&whole);
        neighborhoods.accept(
            nas.clone(),
            current,
            NeighborhoodListing::Listed(Vec::new()),
            &shown,
        );
        assert!(neighborhoods.listing(&whole).is_none());
        assert!(matches!(
            neighborhoods.listing(&nas),
            Some(NeighborhoodListing::Listed(_))
        ));
    }
}
