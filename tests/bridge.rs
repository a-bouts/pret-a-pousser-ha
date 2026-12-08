use std::sync::Mutex;

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use modulo_bridge::ble::LightTransport;
use modulo_bridge::bridge::{
    discovery_payload, handle_command, parse_command, state_payload, StatePublisher, PAYLOAD_OFF,
    PAYLOAD_ON, TOPIC_COMMAND, TOPIC_DISCOVERY, TOPIC_ERROR, TOPIC_STATE, TOPIC_STATUS,
};

#[derive(Default)]
struct FakeTransport {
    calls: Mutex<Vec<bool>>,
    fail: bool,
}

impl FakeTransport {
    fn failing() -> Self {
        Self {
            fail: true,
            ..Self::default()
        }
    }

    fn calls(&self) -> Vec<bool> {
        self.calls.lock().expect("transport lock").clone()
    }
}

#[async_trait]
impl LightTransport for FakeTransport {
    async fn set_power(&self, on: bool) -> Result<()> {
        self.calls.lock().expect("transport lock").push(on);
        if self.fail {
            Err(anyhow!("device unreachable"))
        } else {
            Ok(())
        }
    }
}

#[derive(Default)]
struct FakePublisher {
    messages: Mutex<Vec<(String, Vec<u8>, bool)>>,
}

impl FakePublisher {
    fn messages(&self) -> Vec<(String, Vec<u8>, bool)> {
        self.messages.lock().expect("publisher lock").clone()
    }
}

#[async_trait]
impl StatePublisher for FakePublisher {
    async fn publish(&self, topic: &str, payload: Vec<u8>, retain: bool) -> Result<()> {
        self.messages
            .lock()
            .expect("publisher lock")
            .push((topic.to_owned(), payload, retain));
        Ok(())
    }
}

#[test]
fn commands_are_strictly_upper_case() {
    assert_eq!(parse_command(b"ON"), Some(true));
    assert_eq!(parse_command(b"OFF"), Some(false));
    assert_eq!(parse_command(b"on"), None);
    assert_eq!(parse_command(b""), None);
    assert_eq!(state_payload(true), PAYLOAD_ON.as_bytes());
    assert_eq!(state_payload(false), PAYLOAD_OFF.as_bytes());
}

#[test]
fn discovery_payload_points_to_the_expected_topics() {
    let payload: serde_json::Value =
        serde_json::from_slice(&discovery_payload()).expect("valid discovery JSON");
    assert_eq!(payload["command_topic"], TOPIC_COMMAND);
    assert_eq!(payload["state_topic"], TOPIC_STATE);
    assert_eq!(payload["availability_topic"], TOPIC_STATUS);
    assert_eq!(payload["payload_on"], PAYLOAD_ON);
    assert_eq!(payload["payload_off"], PAYLOAD_OFF);
    assert_eq!(payload["device"]["manufacturer"], "Prêt à Pousser");
    assert_eq!(payload["device"]["model"], "Modulo");
    assert!(payload.get("address").is_none());
    assert!(payload.get("mac").is_none());
}

#[tokio::test]
async fn on_command_writes_both_ramps_and_reports_state() {
    let transport = FakeTransport::default();
    let publisher = FakePublisher::default();

    handle_command(&transport, &publisher, b"ON")
        .await
        .expect("command succeeds");

    assert_eq!(transport.calls(), vec![true]);
    let messages = publisher.messages();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].0, TOPIC_STATE);
    assert_eq!(messages[0].1, PAYLOAD_ON.as_bytes());
    assert!(messages[0].2, "state must be retained");
}

#[tokio::test]
async fn off_command_writes_both_ramps_and_reports_state() {
    let transport = FakeTransport::default();
    let publisher = FakePublisher::default();

    handle_command(&transport, &publisher, b"OFF")
        .await
        .expect("command succeeds");

    assert_eq!(transport.calls(), vec![false]);
    let messages = publisher.messages();
    assert_eq!(messages[0].0, TOPIC_STATE);
    assert_eq!(messages[0].1, PAYLOAD_OFF.as_bytes());
}

#[tokio::test]
async fn ble_failure_publishes_an_error_and_keeps_previous_state() {
    let transport = FakeTransport::failing();
    let publisher = FakePublisher::default();

    let result = handle_command(&transport, &publisher, b"ON").await;

    assert!(result.is_err());
    let messages = publisher.messages();
    assert_eq!(messages.len(), 1, "only the error is published");
    assert_eq!(messages[0].0, TOPIC_ERROR);
    assert!(!messages[0].2, "errors are not retained");
}

#[tokio::test]
async fn unknown_payload_is_ignored() {
    let transport = FakeTransport::default();
    let publisher = FakePublisher::default();

    handle_command(&transport, &publisher, b"toggle")
        .await
        .expect("unknown payload is not an error");

    assert!(transport.calls().is_empty());
    assert!(publisher.messages().is_empty());
}

#[test]
fn discovery_topic_is_the_ha_convention() {
    assert_eq!(
        TOPIC_DISCOVERY,
        format!("homeassistant/switch/{}/config", "modulo")
    );
}
