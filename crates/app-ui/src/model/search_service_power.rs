//! 索引总开关。和「强制重启要确认」一样由服务状态自己守着：关之前先确认，正在关的时候不能再开
//! （停服务、删库还没做完时把服务拉起来，库会在它眼皮底下被删掉）。

use super::{SearchServiceState, SearchServiceStatusRequest};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum IndexPower {
    On,
    /// 对话框开着，服务照常。
    ConfirmingTurnOff,
    /// 在停服务、删库。
    TurningOff,
    /// `turn_off_failure`：停服务或删库没成功的原因。
    Off {
        turn_off_failure: Option<String>,
    },
}

impl SearchServiceState {
    pub(crate) fn turned_off() -> Self {
        Self {
            power: IndexPower::Off {
                turn_off_failure: None,
            },
            ..Self::new()
        }
    }

    /// 关着、正在关：不拉起服务、不查状态、不连已知标签、不记服务问题。
    pub(crate) fn is_off(&self) -> bool {
        matches!(self.power, IndexPower::TurningOff | IndexPower::Off { .. })
    }

    /// 开着 → 先确认；关好了 → 开，返回拉起服务用的请求。确认中、正在关时不理。
    pub(crate) fn press_power_switch(&mut self) -> Option<SearchServiceStatusRequest> {
        match self.power {
            IndexPower::On => {
                self.power = IndexPower::ConfirmingTurnOff;
                None
            }
            IndexPower::Off { .. } => {
                self.power = IndexPower::On;
                Some(self.begin_initial_status_request())
            }
            IndexPower::ConfirmingTurnOff | IndexPower::TurningOff => None,
        }
    }

    pub(crate) fn cancel_turn_off(&mut self) -> bool {
        if self.power != IndexPower::ConfirmingTurnOff {
            return false;
        }
        self.power = IndexPower::On;
        true
    }

    /// 之前的状态、问题记录、恢复、路径设置都不要了。请求代号接着往上数：还在路上的状态回信
    /// 对不上待回的请求，自然被丢掉，再开时也不会撞上新请求的代号。
    pub(crate) fn confirm_turn_off(&mut self) -> bool {
        if self.power != IndexPower::ConfirmingTurnOff {
            return false;
        }
        *self = Self {
            power: IndexPower::TurningOff,
            next_status_generation: self.next_status_generation,
            ..Self::new()
        };
        true
    }

    pub(crate) fn accept_turn_off_outcome(&mut self, outcome: Result<(), String>) {
        if self.power == IndexPower::TurningOff {
            self.power = IndexPower::Off {
                turn_off_failure: outcome.err(),
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use file_search::{IndexedQueryAvailability, SearchServicePhase, SearchServiceStatus};

    use super::*;
    use crate::model::SearchEndpointState;

    fn healthy_status() -> SearchServiceStatus {
        SearchServiceStatus {
            phase: SearchServicePhase::Ready,
            query_availability: IndexedQueryAvailability::Available,
            index_status: None,
        }
    }

    #[test]
    fn turning_off_asks_first_and_cancelling_keeps_the_service() {
        let mut state = SearchServiceState::new();
        let request = state.begin_initial_status_request();
        state.accept_status_request(request, Ok(healthy_status()));

        assert_eq!(state.press_power_switch(), None);
        assert_eq!(state.power, IndexPower::ConfirmingTurnOff);
        assert!(!state.is_off());
        assert!(state.request_status_refresh().is_some());

        assert!(state.cancel_turn_off());
        assert_eq!(state.power, IndexPower::On);
        assert_eq!(state.endpoint, SearchEndpointState::Connected);
    }

    #[test]
    fn a_confirmed_turn_off_forgets_the_service_and_drops_late_replies() {
        let mut state = SearchServiceState::new();
        let late = state.begin_initial_status_request();
        state.observe_query_transport_failure("connection refused");
        state.press_power_switch();

        assert!(state.confirm_turn_off());

        assert_eq!(state.power, IndexPower::TurningOff);
        assert!(state.is_off());
        assert!(state.incidents.is_empty());
        assert!(!state.accept_status_request(late, Ok(healthy_status())));
        assert_eq!(state.request_status_refresh(), None);
        state.observe_query_transport_failure("connection refused");
        assert!(state.incidents.is_empty());
    }

    #[test]
    fn the_switch_cannot_turn_on_until_turning_off_has_finished() {
        let mut state = SearchServiceState::new();
        state.press_power_switch();
        state.confirm_turn_off();

        assert_eq!(state.press_power_switch(), None);
        state.accept_turn_off_outcome(Err("stop failed".to_owned()));
        assert_eq!(
            state.power,
            IndexPower::Off {
                turn_off_failure: Some("stop failed".to_owned())
            }
        );

        let start = state
            .press_power_switch()
            .expect("turning on starts the service");
        assert_eq!(state.power, IndexPower::On);
        assert!(state.accept_status_request(start, Ok(healthy_status())));
        assert_eq!(state.endpoint, SearchEndpointState::Connected);
    }

    #[test]
    fn a_late_turn_off_outcome_does_not_switch_a_running_index_off() {
        let mut state = SearchServiceState::turned_off();
        state.press_power_switch();

        state.accept_turn_off_outcome(Ok(()));

        assert_eq!(state.power, IndexPower::On);
    }
}
