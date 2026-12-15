use std::sync::Mutex;

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use modulo_bridge::ble::LightTransport;
use modulo_bridge::bridge::{
    discovery_payload, handle_command, handle_refresh, parse_command, refresh_discovery_payload,
    state_payload, StatePublisher, PAYLOAD_OFF, PAYLOAD_ON, PAYLOAD_PRESS, TOPIC_COMMAND,
    TOPIC_DISCOVERY, TOPIC_ERROR, TOPIC_REFRESH_COMMAND, TOPIC_REFRESH_DISCOVERY, TOPIC_STATE,
    TOPIC_STATUS,
};

#[derive(Default)]
struct FakeTransport {
    calls: Mutex<Vec<bool>>,
    power: Mutex<bool>,
    fail_set: bool,
    fail_read: bool,
}

impl FakeTransport {
    fn with_power(power: bool) -> Self {
        Self {
            power: Mutex::new(power),
            ..Self::default()
        }
    }

    fn failing_set() -> Self {
        Self {
            fail_set: true,
            ..Self::default()
        }
    }

    fn failing_read() -> Self {
        Self {
            fail_read: true,
            ..Self::default()
        }
    }

    fn calls(&self) -> Vec<bool> {
        self.calls.lock().expect("transport lock").clone()
    }
}

#[async_trait]
impl LightTransport for FakeTransport {
    async fn set_power(&self, on: bool) -> Result<bool> {
        self.calls.lock().expect("transport lock").push(on);
        if self.fail_set {
            Err(anyhow!("device unreachable"))
        } else {
            *self.power.lock().expect("power lock") = on;
            Ok(on)
        }
    }

    async fn read_power(&self) -> Result<bool> {
        if self.fail_read {
            Err(anyhow!("read failed"))
        } else {
            Ok(*self.power.lock().expect("power lock"))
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

#[test]
fn refresh_discovery_payload_points_to_refresh_topic() {
    let payload: serde_json::Value =
        serde_json::from_slice(&refresh_discovery_payload()).expect("valid discovery JSON");
    assert_eq!(payload["command_topic"], TOPIC_REFRESH_COMMAND);
    assert_eq!(payload["availability_topic"], TOPIC_STATUS);
    assert_eq!(payload["payload_press"], PAYLOAD_PRESS);
    assert_eq!(payload["unique_id"], "modulo_refresh");
}

#[tokio::test]
async fn on_command_writes_and_publishes_actual_state() {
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
async fn off_command_writes_and_publishes_actual_state() {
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
async fn refresh_reads_and_publishes_actual_state() {
    let transport = FakeTransport::with_power(true);
    let publisher = FakePublisher::default();

    handle_refresh(&transport, &publisher, PAYLOAD_PRESS.as_bytes())
        .await
        .expect("refresh succeeds");

    assert!(transport.calls().is_empty(), "refresh must not write");
    let messages = publisher.messages();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].0, TOPIC_STATE);
    assert_eq!(messages[0].1, PAYLOAD_ON.as_bytes());
    assert!(messages[0].2);
}

#[tokio::test]
async fn refresh_failure_publishes_an_error() {
    let transport = FakeTransport::failing_read();
    let publisher = FakePublisher::default();

    let result = handle_refresh(&transport, &publisher, PAYLOAD_PRESS.as_bytes()).await;

    assert!(result.is_err());
    let messages = publisher.messages();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].0, TOPIC_ERROR);
    assert!(!messages[0].2);
}

#[tokio::test]
async fn ble_failure_publishes_an_error_and_keeps_previous_state() {
    let transport = FakeTransport::failing_set();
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

#[tokio::test]
async fn unknown_refresh_payload_is_ignored() {
    let transport = FakeTransport::default();
    let publisher = FakePublisher::default();

    handle_refresh(&transport, &publisher, b"X")
        .await
        .expect("unknown refresh is not an error");

    assert!(transport.calls().is_empty());
    assert!(publisher.messages().is_empty());
}

#[test]
fn discovery_topic_is_the_ha_convention() {
    assert_eq!(
        TOPIC_DISCOVERY,
        format!("homeassistant/switch/{}/config", "modulo")
    );
    assert_eq!(
        TOPIC_REFRESH_DISCOVERY,
        format!("homeassistant/button/{}/config", "modulo_refresh")
    );
}
