use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use modulo_bridge::ble::{LightTransport, ModuloBle, Target};
use modulo_bridge::bridge::{
    ble_connected_discovery_payload, handle_intensity_command, handle_refresh,
    handle_schedule_end_command, handle_schedule_start_command, intensity_discovery_payload,
    publish_ble_connection_if_changed, refresh_discovery_payload, schedule_end_discovery_payload,
    schedule_start_discovery_payload, StatePublisher, PAYLOAD_OFF, PAYLOAD_OFFLINE, PAYLOAD_ON,
    PAYLOAD_ONLINE, PAYLOAD_PRESS, TOPIC_BLE_CONNECTED_STATE, TOPIC_DISCOVERY_BLE_CONNECTED,
    TOPIC_DISCOVERY_INTENSITY, TOPIC_DISCOVERY_SCHEDULE_END, TOPIC_DISCOVERY_SCHEDULE_START,
    TOPIC_ERROR, TOPIC_INTENSITY_COMMAND, TOPIC_INTENSITY_STATE, TOPIC_REFRESH_COMMAND,
    TOPIC_REFRESH_DISCOVERY, TOPIC_SCHEDULE_END_COMMAND, TOPIC_SCHEDULE_END_STATE,
    TOPIC_SCHEDULE_START_COMMAND, TOPIC_SCHEDULE_START_STATE, TOPIC_STATUS,
};
use modulo_bridge::protocol::{intensity_to_level, level_to_intensity, DayTime, RampSchedule};

struct FakeTransport {
    levels: Mutex<Vec<u8>>,
    level: Mutex<u8>,
    schedule: Mutex<RampSchedule>,
    fail_set: bool,
    fail_read: bool,
    fail_schedule_read: bool,
    fail_schedule_set: bool,
    connected: AtomicBool,
}

impl Default for FakeTransport {
    fn default() -> Self {
        Self {
            levels: Mutex::new(Vec::new()),
            level: Mutex::new(0),
            schedule: Mutex::new(RampSchedule {
                start: DayTime::from_seconds(9 * 3600).unwrap(),
                end: DayTime::from_seconds(20 * 3600).unwrap(),
            }),
            fail_set: false,
            fail_read: false,
            fail_schedule_read: false,
            fail_schedule_set: false,
            connected: AtomicBool::new(false),
        }
    }
}

impl FakeTransport {
    fn with_level(level: u8) -> Self {
        Self {
            level: Mutex::new(level),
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
    fn failing_schedule_read() -> Self {
        Self {
            fail_schedule_read: true,
            ..Self::default()
        }
    }
    fn failing_schedule_set() -> Self {
        Self {
            fail_schedule_set: true,
            ..Self::default()
        }
    }
    fn levels(&self) -> Vec<u8> {
        self.levels.lock().expect("transport lock").clone()
    }
    fn set_connected(&self, connected: bool) {
        self.connected.store(connected, Ordering::Relaxed);
    }
}

#[async_trait]
impl LightTransport for FakeTransport {
    async fn set_level(&self, level: u8) -> Result<u8> {
        self.levels.lock().expect("transport lock").push(level);
        if self.fail_set {
            Err(anyhow!("device unreachable"))
        } else {
            *self.level.lock().expect("level lock") = level;
            Ok(level)
        }
    }
    async fn read_level(&self) -> Result<u8> {
        if self.fail_read {
            Err(anyhow!("read failed"))
        } else {
            Ok(*self.level.lock().expect("level lock"))
        }
    }
    async fn read_schedule(&self) -> Result<RampSchedule> {
        if self.fail_schedule_read {
            Err(anyhow!("schedule read failed"))
        } else {
            Ok(*self.schedule.lock().expect("schedule lock"))
        }
    }
    async fn set_schedule(&self, schedule: RampSchedule) -> Result<RampSchedule> {
        if self.fail_schedule_set {
            Err(anyhow!("schedule write failed"))
        } else {
            *self.schedule.lock().expect("schedule lock") = schedule;
            Ok(schedule)
        }
    }
    fn is_connected(&self) -> bool {
        self.connected.load(Ordering::Relaxed)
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
fn intensity_mapping_round_trips() {
    assert_eq!(intensity_to_level("eteint"), Some(0));
    assert_eq!(intensity_to_level("faible"), Some(25));
    assert_eq!(intensity_to_level("moyen"), Some(50));
    assert_eq!(intensity_to_level("intense"), Some(100));
    assert_eq!(intensity_to_level("nope"), None);
    assert_eq!(level_to_intensity(0), "eteint");
    assert_eq!(level_to_intensity(25), "faible");
    assert_eq!(level_to_intensity(50), "moyen");
    assert_eq!(level_to_intensity(100), "intense");
}

#[test]
fn intensity_discovery_payload_points_to_expected_topics() {
    let payload: serde_json::Value =
        serde_json::from_slice(&intensity_discovery_payload()).expect("valid discovery JSON");
    assert_eq!(payload["command_topic"], TOPIC_INTENSITY_COMMAND);
    assert_eq!(payload["state_topic"], TOPIC_INTENSITY_STATE);
    assert_eq!(payload["availability_topic"], TOPIC_STATUS);
    assert_eq!(
        payload["options"],
        serde_json::json!(["eteint", "faible", "moyen", "intense"])
    );
    assert_eq!(payload["device"]["manufacturer"], "Prêt à Pousser");
}

#[test]
fn schedule_discovery_payloads_point_to_expected_topics() {
    let start: serde_json::Value =
        serde_json::from_slice(&schedule_start_discovery_payload()).expect("valid discovery JSON");
    let end: serde_json::Value =
        serde_json::from_slice(&schedule_end_discovery_payload()).expect("valid discovery JSON");
    assert_eq!(start["command_topic"], TOPIC_SCHEDULE_START_COMMAND);
    assert_eq!(start["state_topic"], TOPIC_SCHEDULE_START_STATE);
    assert_eq!(end["command_topic"], TOPIC_SCHEDULE_END_COMMAND);
    assert_eq!(end["state_topic"], TOPIC_SCHEDULE_END_STATE);
}

#[test]
fn refresh_discovery_payload_points_to_refresh_topic() {
    let payload: serde_json::Value =
        serde_json::from_slice(&refresh_discovery_payload()).expect("valid discovery JSON");
    assert_eq!(payload["command_topic"], TOPIC_REFRESH_COMMAND);
    assert_eq!(payload["availability_topic"], TOPIC_STATUS);
    assert_eq!(payload["payload_press"], PAYLOAD_PRESS);
}

#[test]
fn ble_connected_discovery_payload_points_to_state_topic() {
    let payload: serde_json::Value =
        serde_json::from_slice(&ble_connected_discovery_payload()).expect("valid discovery JSON");
    assert_eq!(payload["state_topic"], TOPIC_BLE_CONNECTED_STATE);
    assert_eq!(payload["payload_on"], PAYLOAD_ON);
    assert_eq!(payload["payload_off"], PAYLOAD_OFF);
    assert_eq!(payload["device_class"], "connectivity");
    assert_eq!(payload["availability_topic"], TOPIC_STATUS);
    assert_eq!(
        TOPIC_DISCOVERY_BLE_CONNECTED,
        "homeassistant/binary_sensor/modulo_ble_connected/config"
    );
}

#[test]
fn modulo_ble_starts_disconnected() {
    let transport = ModuloBle::new(Target::new(None, Some("Modulo")).expect("valid target"));
    assert!(!transport.is_connected());
    assert!(!LightTransport::is_connected(&transport));
}

#[tokio::test]
async fn ble_connection_state_is_published_on_change_only() {
    let transport = FakeTransport::default();
    let publisher = FakePublisher::default();
    let mut last = None;

    transport.set_connected(true);
    publish_ble_connection_if_changed(&transport, &publisher, &mut last, true)
        .await
        .expect("initial publish succeeds");
    assert_eq!(publisher.messages().len(), 1);
    assert_eq!(publisher.messages()[0].0, TOPIC_BLE_CONNECTED_STATE);
    assert_eq!(publisher.messages()[0].1, PAYLOAD_ON.as_bytes());
    assert!(publisher.messages()[0].2);

    publish_ble_connection_if_changed(&transport, &publisher, &mut last, false)
        .await
        .expect("unchanged state succeeds");
    assert_eq!(publisher.messages().len(), 1);

    transport.set_connected(false);
    publish_ble_connection_if_changed(&transport, &publisher, &mut last, false)
        .await
        .expect("disconnect publish succeeds");
    assert_eq!(publisher.messages().len(), 2);
    assert_eq!(publisher.messages()[1].1, PAYLOAD_OFF.as_bytes());
}

#[tokio::test]
async fn intensity_command_writes_and_publishes_actual_state() {
    let transport = FakeTransport::default();
    let publisher = FakePublisher::default();
    handle_intensity_command(&transport, &publisher, b"intense")
        .await
        .expect("command succeeds");
    assert_eq!(transport.levels(), vec![100]);
    let messages = publisher.messages();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].0, TOPIC_INTENSITY_STATE);
    assert_eq!(messages[0].1, b"intense");
    assert!(messages[0].2);
}

#[tokio::test]
async fn intensity_off_command_writes_zero() {
    let transport = FakeTransport::with_level(100);
    let publisher = FakePublisher::default();
    handle_intensity_command(&transport, &publisher, b"eteint")
        .await
        .expect("command succeeds");
    assert_eq!(transport.levels(), vec![0]);
    assert_eq!(publisher.messages()[0].1, b"eteint");
}

#[tokio::test]
async fn unknown_intensity_is_ignored() {
    let transport = FakeTransport::default();
    let publisher = FakePublisher::default();
    handle_intensity_command(&transport, &publisher, b"ultra")
        .await
        .expect("ignored");
    assert!(transport.levels().is_empty());
    assert!(publisher.messages().is_empty());
}

#[tokio::test]
async fn schedule_start_command_updates_start_and_publishes_both() {
    let transport = FakeTransport::default();
    let publisher = FakePublisher::default();
    handle_schedule_start_command(&transport, &publisher, b"08:30:00")
        .await
        .expect("command succeeds");
    let messages = publisher.messages();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0].0, TOPIC_SCHEDULE_START_STATE);
    assert_eq!(messages[0].1, b"08:30:00");
    assert_eq!(messages[1].0, TOPIC_SCHEDULE_END_STATE);
    assert_eq!(messages[1].1, b"20:00:00");
}

#[tokio::test]
async fn schedule_end_command_updates_end_and_publishes_both() {
    let transport = FakeTransport::default();
    let publisher = FakePublisher::default();
    handle_schedule_end_command(&transport, &publisher, b"21:45:00")
        .await
        .expect("command succeeds");
    let messages = publisher.messages();
    assert_eq!(messages[0].1, b"09:00:00");
    assert_eq!(messages[1].1, b"21:45:00");
}

#[tokio::test]
async fn invalid_schedule_is_ignored() {
    let transport = FakeTransport::default();
    let publisher = FakePublisher::default();
    handle_schedule_start_command(&transport, &publisher, b"nope")
        .await
        .expect("ignored");
    assert!(publisher.messages().is_empty());
}

#[tokio::test]
async fn refresh_reads_and_publishes_actual_state() {
    let transport = FakeTransport::with_level(50);
    let publisher = FakePublisher::default();
    handle_refresh(&transport, &publisher, PAYLOAD_PRESS.as_bytes())
        .await
        .expect("refresh succeeds");
    let messages = publisher.messages();
    assert_eq!(messages.len(), 3);
    assert_eq!(messages[0].0, TOPIC_INTENSITY_STATE);
    assert_eq!(messages[0].1, b"moyen");
    assert_eq!(messages[1].0, TOPIC_SCHEDULE_START_STATE);
    assert_eq!(messages[2].0, TOPIC_SCHEDULE_END_STATE);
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
async fn ble_failure_publishes_an_error() {
    let transport = FakeTransport::failing_set();
    let publisher = FakePublisher::default();
    let result = handle_intensity_command(&transport, &publisher, b"moyen").await;
    assert!(result.is_err());
    let messages = publisher.messages();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].0, TOPIC_ERROR);
}

#[tokio::test]
async fn schedule_read_failure_publishes_an_error() {
    let transport = FakeTransport::failing_schedule_read();
    let publisher = FakePublisher::default();
    let result = handle_schedule_start_command(&transport, &publisher, b"08:30:00").await;
    assert!(result.is_err());
    let messages = publisher.messages();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].0, TOPIC_ERROR);
}

#[tokio::test]
async fn schedule_set_failure_publishes_an_error() {
    let transport = FakeTransport::failing_schedule_set();
    let publisher = FakePublisher::default();
    let result = handle_schedule_start_command(&transport, &publisher, b"08:30:00").await;
    assert!(result.is_err());
    let messages = publisher.messages();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].0, TOPIC_ERROR);
}

#[tokio::test]
async fn unknown_refresh_payload_is_ignored() {
    let transport = FakeTransport::default();
    let publisher = FakePublisher::default();
    handle_refresh(&transport, &publisher, b"X")
        .await
        .expect("ignored");
    assert!(publisher.messages().is_empty());
}

#[test]
fn discovery_topics_follow_ha_convention() {
    assert_eq!(
        TOPIC_DISCOVERY_INTENSITY,
        "homeassistant/select/modulo_intensity/config"
    );
    assert_eq!(
        TOPIC_DISCOVERY_SCHEDULE_START,
        "homeassistant/time/modulo_schedule_start/config"
    );
    assert_eq!(
        TOPIC_DISCOVERY_SCHEDULE_END,
        "homeassistant/time/modulo_schedule_end/config"
    );
    assert_eq!(
        TOPIC_REFRESH_DISCOVERY,
        "homeassistant/button/modulo_refresh/config"
    );
    let _ = (PAYLOAD_ONLINE, PAYLOAD_OFFLINE);
}
