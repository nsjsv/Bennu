use std::time::Duration;

use tokio::sync::broadcast::error::TryRecvError;
use tokio::time::timeout;

use super::{
    files_map, meta, prepare, prepare_with, remote_device, spawn_receive, ReceiveServer,
    TEST_TIMEOUT,
};
use crate::{ServiceEvent, ServiceEvents, ServiceEventsError, EVENT_CAPACITY};

impl ServiceEvents {
    pub(crate) fn try_recv(&mut self) -> Result<ServiceEvent, TryRecvError> {
        self.received
            .try_recv()
            .or_else(|_| self.devices.try_recv())
    }
}

pub(super) async fn wait_for(
    events: &mut ServiceEvents,
    want: fn(&ServiceEvent) -> bool,
) -> ServiceEvent {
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
    pub(super) async fn delivery_after_discovery_lag(&mut self) -> ServiceEvent {
        timeout(TEST_TIMEOUT, async {
            while self.events.received.is_empty() {
                tokio::task::yield_now().await;
            }
            for index in 0..=EVENT_CAPACITY {
                let device = remote_device(&index.to_string(), "Phone");
                self.discovery
                    .send(ServiceEvent::DeviceSeen(device))
                    .unwrap();
            }
            let mut delivery = None;
            let mut missed = 0;
            for _ in 0..EVENT_CAPACITY + 2 {
                match self.events.recv().await {
                    Ok(ServiceEvent::DeviceSeen(_)) => continue,
                    Ok(event) => assert!(delivery.replace(event).is_none()),
                    Err(ServiceEventsError::DevicesLagged(count)) => missed += count,
                    Err(ServiceEventsError::Closed) => panic!("服务提前关闭"),
                }
            }
            assert_eq!(missed, 1);
            assert!(matches!(self.events.try_recv(), Err(TryRecvError::Empty)));
            delivery.unwrap()
        })
        .await
        .unwrap()
    }
}

#[tokio::test]
async fn waiting_for_room_to_ask_does_not_extend_the_confirmation_deadline() {
    let mut server = spawn_receive(false, Duration::from_millis(200)).await;
    let held = server
        .deliveries
        .try_reserve_many(EVENT_CAPACITY - 1)
        .unwrap();
    let files = files_map(vec![("0", meta("0", "a.txt", 5))]);
    let response = timeout(TEST_TIMEOUT, prepare(&server, files))
        .await
        .unwrap();
    assert_eq!(response.status(), 403);
    drop(held);
    assert!(matches!(server.events.try_recv(), Err(TryRecvError::Empty)));
}

#[tokio::test]
async fn closing_the_subscription_releases_a_pending_request() {
    let mut server = spawn_receive(false, crate::receive::CONFIRM_TIMEOUT).await;
    let sending = tokio::spawn(prepare_with(
        server.sender.client.clone(),
        server.base.clone(),
        files_map(vec![("0", meta("0", "a.txt", 5))]),
    ));
    let ServiceEvent::IncomingRequest { session_id, .. } = server.events.recv().await.unwrap()
    else {
        panic!("应先发出确认请求");
    };
    drop(server.events);
    let response = timeout(TEST_TIMEOUT, sending).await.unwrap().unwrap();
    assert_eq!(response.status(), 503);
    assert!(!server.state.resolve_pending(&session_id, true));
}
