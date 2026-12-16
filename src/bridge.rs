use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use rumqttc::{AsyncClient, Event, LastWill, MqttOptions, Packet, QoS};
use serde_json::json;
use tokio::signal;
use tracing::{info, warn};

use crate::ble::LightTransport;
use crate::config::MqttSettings;
use crate::protocol::{
    intensity_to_level, level_to_intensity, DayTime, RampSchedule, INTENSITY_OPTIONS,
};

pub const TOPIC_INTENSITY_COMMAND: &str = "modulo/intensity/set";
pub const TOPIC_INTENSITY_STATE: &str = "modulo/intensity/state";
pub const TOPIC_SCHEDULE_START_COMMAND: &str = "modulo/schedule/start/set";
pub const TOPIC_SCHEDULE_START_STATE: &str = "modulo/schedule/start/state";
pub const TOPIC_SCHEDULE_END_COMMAND: &str = "modulo/schedule/end/set";
pub const TOPIC_SCHEDULE_END_STATE: &str = "modulo/schedule/end/state";
pub const TOPIC_STATUS: &str = "modulo/bridge/status";
pub const TOPIC_ERROR: &str = "modulo/bridge/error";
pub const TOPIC_BLE_CONNECTED_STATE: &str = "modulo/ble/connected/state";
pub const TOPIC_DISCOVERY_INTENSITY: &str = "homeassistant/select/modulo_intensity/config";
pub const TOPIC_DISCOVERY_SCHEDULE_START: &str = "homeassistant/time/modulo_schedule_start/config";
pub const TOPIC_DISCOVERY_SCHEDULE_END: &str = "homeassistant/time/modulo_schedule_end/config";
pub const TOPIC_REFRESH_COMMAND: &str = "modulo/refresh/set";
pub const TOPIC_REFRESH_DISCOVERY: &str = "homeassistant/button/modulo_refresh/config";
pub const TOPIC_DISCOVERY_BLE_CONNECTED: &str =
    "homeassistant/binary_sensor/modulo_ble_connected/config";

pub const PAYLOAD_ONLINE: &str = "online";
pub const PAYLOAD_OFFLINE: &str = "offline";
pub const PAYLOAD_PRESS: &str = "PRESS";
pub const PAYLOAD_ON: &str = "ON";
pub const PAYLOAD_OFF: &str = "OFF";

const DEVICE_ID: &str = "modulo";
const INTENSITY_ID: &str = "modulo_intensity";
const SCHEDULE_START_ID: &str = "modulo_schedule_start";
const SCHEDULE_END_ID: &str = "modulo_schedule_end";
const REFRESH_ID: &str = "modulo_refresh";
const BLE_CONNECTED_ID: &str = "modulo_ble_connected";

fn device() -> serde_json::Value {
    json!({
        "identifiers": [DEVICE_ID],
        "name": "Modulo",
        "manufacturer": "Prêt à Pousser",
        "model": "Modulo",
    })
}

#[must_use]
pub fn intensity_discovery_payload() -> Vec<u8> {
    json!({
        "name": "Intensity",
        "unique_id": INTENSITY_ID,
        "object_id": "modulo_intensity",
        "icon": "mdi:flower",
        "command_topic": TOPIC_INTENSITY_COMMAND,
        "state_topic": TOPIC_INTENSITY_STATE,
        "availability_topic": TOPIC_STATUS,
        "options": INTENSITY_OPTIONS,
        "device": device(),
        "origin": { "name": "modulo-bridge" },
    })
    .to_string()
    .into_bytes()
}

#[must_use]
pub fn schedule_start_discovery_payload() -> Vec<u8> {
    json!({
        "name": "Schedule start",
        "unique_id": SCHEDULE_START_ID,
        "object_id": "modulo_schedule_start",
        "icon": "mdi:clock-start",
        "command_topic": TOPIC_SCHEDULE_START_COMMAND,
        "state_topic": TOPIC_SCHEDULE_START_STATE,
        "availability_topic": TOPIC_STATUS,
        "device": device(),
        "origin": { "name": "modulo-bridge" },
    })
    .to_string()
    .into_bytes()
}

#[must_use]
pub fn schedule_end_discovery_payload() -> Vec<u8> {
    json!({
        "name": "Schedule end",
        "unique_id": SCHEDULE_END_ID,
        "object_id": "modulo_schedule_end",
        "icon": "mdi:clock-end",
        "command_topic": TOPIC_SCHEDULE_END_COMMAND,
        "state_topic": TOPIC_SCHEDULE_END_STATE,
        "availability_topic": TOPIC_STATUS,
        "device": device(),
        "origin": { "name": "modulo-bridge" },
    })
    .to_string()
    .into_bytes()
}

#[must_use]
pub fn refresh_discovery_payload() -> Vec<u8> {
    json!({
        "name": "Refresh state",
        "unique_id": REFRESH_ID,
        "object_id": "modulo_refresh",
        "icon": "mdi:refresh",
        "command_topic": TOPIC_REFRESH_COMMAND,
        "availability_topic": TOPIC_STATUS,
        "payload_press": PAYLOAD_PRESS,
        "device": { "identifiers": [DEVICE_ID] },
        "origin": { "name": "modulo-bridge" },
    })
    .to_string()
    .into_bytes()
}

#[must_use]
pub fn ble_connected_discovery_payload() -> Vec<u8> {
    json!({
        "name": "BLE connected",
        "unique_id": BLE_CONNECTED_ID,
        "object_id": BLE_CONNECTED_ID,
        "icon": "mdi:bluetooth-connect",
        "device_class": "connectivity",
        "state_topic": TOPIC_BLE_CONNECTED_STATE,
        "payload_on": PAYLOAD_ON,
        "payload_off": PAYLOAD_OFF,
        "availability_topic": TOPIC_STATUS,
        "device": device(),
        "origin": { "name": "modulo-bridge" },
    })
    .to_string()
    .into_bytes()
}

#[async_trait]
pub trait StatePublisher: Send + Sync {
    async fn publish(&self, topic: &str, payload: Vec<u8>, retain: bool) -> Result<()>;
}

struct MqttPublisher {
    client: AsyncClient,
}

#[async_trait]
impl StatePublisher for MqttPublisher {
    async fn publish(&self, topic: &str, payload: Vec<u8>, retain: bool) -> Result<()> {
        self.client
            .publish(topic, QoS::AtLeastOnce, retain, payload)
            .await?;
        Ok(())
    }
}

async fn publish_error(publisher: &dyn StatePublisher, error: &anyhow::Error) {
    publisher
        .publish(TOPIC_ERROR, format!("{error:#}").into_bytes(), false)
        .await
        .ok();
}

/// Publish the BLE session state only when it changes. `force` is used on (re)connect.
pub async fn publish_ble_connection_if_changed(
    transport: &dyn LightTransport,
    publisher: &dyn StatePublisher,
    last: &mut Option<bool>,
    force: bool,
) -> Result<()> {
    let connected = transport.is_connected();
    if !force && *last == Some(connected) {
        return Ok(());
    }
    let payload = if connected { PAYLOAD_ON } else { PAYLOAD_OFF };
    publisher
        .publish(TOPIC_BLE_CONNECTED_STATE, payload.as_bytes().to_vec(), true)
        .await?;
    *last = Some(connected);
    Ok(())
}

async fn publish_intensity(publisher: &dyn StatePublisher, level: u8) -> Result<()> {
    publisher
        .publish(
            TOPIC_INTENSITY_STATE,
            level_to_intensity(level).as_bytes().to_vec(),
            true,
        )
        .await
}

async fn publish_schedule(publisher: &dyn StatePublisher, schedule: RampSchedule) -> Result<()> {
    publisher
        .publish(
            TOPIC_SCHEDULE_START_STATE,
            schedule.start.to_string().into_bytes(),
            true,
        )
        .await?;
    publisher
        .publish(
            TOPIC_SCHEDULE_END_STATE,
            schedule.end.to_string().into_bytes(),
            true,
        )
        .await
}

pub async fn handle_intensity_command(
    transport: &dyn LightTransport,
    publisher: &dyn StatePublisher,
    payload: &[u8],
) -> Result<()> {
    let value = String::from_utf8_lossy(payload).trim().to_string();
    let Some(level) = intensity_to_level(&value) else {
        warn!(payload = %value, "ignoring unknown intensity command");
        return Ok(());
    };
    match transport.set_level(level).await {
        Ok(actual) => {
            publish_intensity(publisher, actual).await?;
            info!(requested = %value, level = actual, state = level_to_intensity(actual), "intensity updated");
            Ok(())
        }
        Err(error) => {
            warn!(%error, "intensity update failed");
            publish_error(publisher, &error).await;
            Err(error)
        }
    }
}

pub async fn handle_schedule_start_command(
    transport: &dyn LightTransport,
    publisher: &dyn StatePublisher,
    payload: &[u8],
) -> Result<()> {
    let value = String::from_utf8_lossy(payload).trim().to_string();
    let start = match value.parse::<DayTime>() {
        Ok(time) => time,
        Err(error) => {
            warn!(payload = %value, %error, "ignoring invalid schedule start");
            return Ok(());
        }
    };
    let current = match transport.read_schedule().await {
        Ok(schedule) => schedule,
        Err(error) => {
            warn!(%error, "failed to read current schedule before start update");
            publish_error(publisher, &error).await;
            return Err(error);
        }
    };
    let next = RampSchedule {
        start,
        end: current.end,
    };
    match transport.set_schedule(next).await {
        Ok(actual) => {
            publish_schedule(publisher, actual).await?;
            info!(start = %actual.start, end = %actual.end, "schedule start updated");
            Ok(())
        }
        Err(error) => {
            warn!(%error, "schedule start update failed");
            publish_error(publisher, &error).await;
            Err(error)
        }
    }
}

pub async fn handle_schedule_end_command(
    transport: &dyn LightTransport,
    publisher: &dyn StatePublisher,
    payload: &[u8],
) -> Result<()> {
    let value = String::from_utf8_lossy(payload).trim().to_string();
    let end = match value.parse::<DayTime>() {
        Ok(time) => time,
        Err(error) => {
            warn!(payload = %value, %error, "ignoring invalid schedule end");
            return Ok(());
        }
    };
    let current = match transport.read_schedule().await {
        Ok(schedule) => schedule,
        Err(error) => {
            warn!(%error, "failed to read current schedule before end update");
            publish_error(publisher, &error).await;
            return Err(error);
        }
    };
    let next = RampSchedule {
        start: current.start,
        end,
    };
    match transport.set_schedule(next).await {
        Ok(actual) => {
            publish_schedule(publisher, actual).await?;
            info!(start = %actual.start, end = %actual.end, "schedule end updated");
            Ok(())
        }
        Err(error) => {
            warn!(%error, "schedule end update failed");
            publish_error(publisher, &error).await;
            Err(error)
        }
    }
}

pub async fn handle_refresh(
    transport: &dyn LightTransport,
    publisher: &dyn StatePublisher,
    payload: &[u8],
) -> Result<()> {
    if payload != PAYLOAD_PRESS.as_bytes() {
        warn!(payload = %String::from_utf8_lossy(payload), "ignoring unknown refresh payload");
        return Ok(());
    }
    let level = match transport.read_level().await {
        Ok(level) => level,
        Err(error) => {
            warn!(%error, "state refresh failed");
            publish_error(publisher, &error).await;
            return Err(error);
        }
    };
    let schedule = match transport.read_schedule().await {
        Ok(schedule) => schedule,
        Err(error) => {
            warn!(%error, "schedule refresh failed");
            publish_error(publisher, &error).await;
            return Err(error);
        }
    };
    publish_intensity(publisher, level).await?;
    publish_schedule(publisher, schedule).await?;
    info!(level, intensity = level_to_intensity(level), start = %schedule.start, end = %schedule.end, "state refreshed");
    Ok(())
}

pub async fn run(settings: MqttSettings, transport: Arc<dyn LightTransport>) -> Result<()> {
    let mut options = MqttOptions::new(&settings.client_id, &settings.host, settings.port);
    options.set_keep_alive(settings.keep_alive);
    options.set_last_will(LastWill::new(
        TOPIC_STATUS,
        PAYLOAD_OFFLINE,
        QoS::AtLeastOnce,
        true,
    ));

    match (&settings.username, &settings.password) {
        (Some(username), Some(password)) => {
            options.set_credentials(username, password);
        }
        (None, None) => {}
        _ => {
            return Err(anyhow!(
                "MQTT_USERNAME and MQTT_PASSWORD must be set together"
            ))
        }
    }

    let (client, mut eventloop) = AsyncClient::new(options, 32);
    let publisher = MqttPublisher {
        client: client.clone(),
    };

    let shutdown = shutdown_signal();
    tokio::pin!(shutdown);

    let mut ble_tick = tokio::time::interval(Duration::from_secs(1));
    let mut last_ble_connected: Option<bool> = None;
    let mut mqtt_connected = false;

    loop {
        tokio::select! {
            () = &mut shutdown => {
                info!("shutting down");
                publisher
                    .publish(TOPIC_STATUS, PAYLOAD_OFFLINE.as_bytes().to_vec(), true)
                    .await
                    .ok();
                client.disconnect().await.ok();
                let _ = tokio::time::timeout(Duration::from_secs(2), eventloop.poll()).await;
                return Ok(());
            }
            event = eventloop.poll() => {
                match event {
                    Ok(Event::Incoming(Packet::ConnAck(_))) => {
                        mqtt_connected = true;
                        info!(host = %settings.host, port = settings.port, "MQTT connected");
                        for topic in [
                            TOPIC_INTENSITY_COMMAND,
                            TOPIC_SCHEDULE_START_COMMAND,
                            TOPIC_SCHEDULE_END_COMMAND,
                            TOPIC_REFRESH_COMMAND,
                        ] {
                            client.subscribe(topic, QoS::AtLeastOnce).await.with_context(|| format!("subscribe to {topic}"))?;
                        }
                        publisher.publish(TOPIC_DISCOVERY_INTENSITY, intensity_discovery_payload(), true).await.context("publish intensity discovery")?;
                        publisher.publish(TOPIC_DISCOVERY_SCHEDULE_START, schedule_start_discovery_payload(), true).await.context("publish schedule start discovery")?;
                        publisher.publish(TOPIC_DISCOVERY_SCHEDULE_END, schedule_end_discovery_payload(), true).await.context("publish schedule end discovery")?;
                        publisher.publish(TOPIC_REFRESH_DISCOVERY, refresh_discovery_payload(), true).await.context("publish refresh discovery")?;
                        publisher.publish(TOPIC_DISCOVERY_BLE_CONNECTED, ble_connected_discovery_payload(), true).await.context("publish BLE connection discovery")?;
                        publish_ble_connection_if_changed(transport.as_ref(), &publisher, &mut last_ble_connected, true).await.context("publish BLE connection state")?;
                        publisher.publish(TOPIC_STATUS, PAYLOAD_ONLINE.as_bytes().to_vec(), true).await.context("publish availability")?;
                    }
                    Ok(Event::Incoming(Packet::Publish(message))) => {
                        if message.topic == TOPIC_INTENSITY_COMMAND {
                            let _ = handle_intensity_command(transport.as_ref(), &publisher, &message.payload).await;
                        } else if message.topic == TOPIC_SCHEDULE_START_COMMAND {
                            let _ = handle_schedule_start_command(transport.as_ref(), &publisher, &message.payload).await;
                        } else if message.topic == TOPIC_SCHEDULE_END_COMMAND {
                            let _ = handle_schedule_end_command(transport.as_ref(), &publisher, &message.payload).await;
                        } else if message.topic == TOPIC_REFRESH_COMMAND {
                            let _ = handle_refresh(transport.as_ref(), &publisher, &message.payload).await;
                        }
                    }
                    Ok(_) => {}
                    Err(error) => {
                        mqtt_connected = false;
                        last_ble_connected = None;
                        warn!(%error, "MQTT connection error, retrying");
                        tokio::time::sleep(Duration::from_secs(2)).await;
                    }
                }
            }
            tick = ble_tick.tick() => {
                let _ = tick;
                if mqtt_connected {
                    if let Err(error) = publish_ble_connection_if_changed(transport.as_ref(), &publisher, &mut last_ble_connected, false).await {
                        warn!(%error, "failed to publish BLE connection state");
                    }
                }
            }
        }
    }
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut sigterm = signal(SignalKind::terminate()).expect("install SIGTERM handler");
        tokio::select! {
            _ = signal::ctrl_c() => {}
            _ = sigterm.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = signal::ctrl_c().await;
    }
}
