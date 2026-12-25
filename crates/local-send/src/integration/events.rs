use std::time::Duration;

use tokio::sync::mpsc;
use tokio::time::timeout;

use super::{files_map, meta, prepare, prepare_with, spawn_receive, ReceiveServer, TEST_TIMEOUT};
use crate::{DeviceInfo, ReceiveEvent, ServiceEvent, ServiceEvents, EVENT_CAPACITY};

impl ServiceEvents {
    /// 没有设备进出，接收端也没报错。
    pub(crate) fn assert_quiet(&mut self) {
        assert!(self.devices.is_empty());
        assert!(self.receiver_failure.is_empty());
    }
}

pub(super) async fn wait_for(
    events: &mut mpsc::Receiver<ReceiveEvent>,
    want: fn(&ReceiveEvent) -> bool,
) -> ReceiveEvent {
    timeout(TEST_TIMEOUT, async {
        loop {
            let event = events.recv().await.unwrap();
            if want(&event) {
                return event;
            }
        }
    })
    .await
    .unwrap()
}

impl ReceiveServer {
    pub(super) async fn next_event(&mut self) -> ReceiveEvent {
        wait_for(&mut self.events, |_| true).await
    }

    pub(super) async fn next_device_seen(&mut self) -> DeviceInfo {
        let event = timeout(TEST_TIMEOUT, self.service_events.recv())
            .await
            .unwrap()
            .unwrap();
        let ServiceEvent::DeviceSeen(device) = event else {
            panic!("{event:?}");
        };
        device
    }
}

#[tokio::test]
async fn waiting_for_room_to_ask_does_not_extend_the_confirmation_deadline() {
    let mut server = spawn_receive(false, Duration::from_millis(200)).await;
    let held = server
        .state
        .inbox
        .events
        .try_reserve_many(EVENT_CAPACITY - 1)
        .unwrap();
    let files = files_map(vec![("0", meta("0", "a.txt", 5))]);
    let response = timeout(TEST_TIMEOUT, prepare(&server, files))
        .await
        .unwrap();
    assert_eq!(response.status(), 403);
    drop(held);
    assert!(matches!(
        server.events.try_recv(),
        Err(mpsc::error::TryRecvError::Empty)
    ));
}

#[tokio::test]
async fn closing_the_subscription_releases_a_pending_request() {
    let mut server = spawn_receive(false, crate::receive::CONFIRM_TIMEOUT).await;
    let sending = tokio::spawn(prepare_with(
        server.sender.client.clone(),
        server.base.clone(),
        files_map(vec![("0", meta("0", "a.txt", 5))]),
    ));
    let ReceiveEvent::IncomingRequest { session_id, .. } = server.events.recv().await.unwrap()
    else {
        panic!("应先发出确认请求");
    };
    drop(server.events);
    let response = timeout(TEST_TIMEOUT, sending).await.unwrap().unwrap();
    assert_eq!(response.status(), 503);
    assert!(!server.state.resolve_pending(&session_id, true));
}
