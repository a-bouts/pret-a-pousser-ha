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

pub const TOPIC_COMMAND: &str = "modulo/switch/set";
pub const TOPIC_STATE: &str = "modulo/switch/state";
pub const TOPIC_STATUS: &str = "modulo/bridge/status";
pub const TOPIC_ERROR: &str = "modulo/bridge/error";
pub const TOPIC_DISCOVERY: &str = "homeassistant/switch/modulo/config";
pub const TOPIC_REFRESH_COMMAND: &str = "modulo/refresh/set";
pub const TOPIC_REFRESH_DISCOVERY: &str = "homeassistant/button/modulo_refresh/config";

pub const PAYLOAD_ON: &str = "ON";
pub const PAYLOAD_OFF: &str = "OFF";
pub const PAYLOAD_ONLINE: &str = "online";
pub const PAYLOAD_OFFLINE: &str = "offline";
pub const PAYLOAD_PRESS: &str = "PRESS";

const ENTITY_ID: &str = "modulo_switch";
const REFRESH_ID: &str = "modulo_refresh";

#[must_use]
pub fn parse_command(payload: &[u8]) -> Option<bool> {
    match payload {
        b"ON" => Some(true),
        b"OFF" => Some(false),
        _ => None,
    }
}

#[must_use]
pub fn state_payload(on: bool) -> &'static [u8] {
    if on {
        PAYLOAD_ON.as_bytes()
    } else {
        PAYLOAD_OFF.as_bytes()
    }
}

/// Home Assistant MQTT discovery payload for the Modulo switch.
#[must_use]
pub fn discovery_payload() -> Vec<u8> {
    json!({
        "name": "Modulo",
        "unique_id": ENTITY_ID,
        "object_id": "modulo",
        "icon": "mdi:flower",
        "state_topic": TOPIC_STATE,
        "command_topic": TOPIC_COMMAND,
        "availability_topic": TOPIC_STATUS,
        "payload_on": PAYLOAD_ON,
        "payload_off": PAYLOAD_OFF,
        "state_on": PAYLOAD_ON,
        "state_off": PAYLOAD_OFF,
        "device": {
            "identifiers": [ENTITY_ID],
            "name": "Modulo",
            "manufacturer": "Prêt à Pousser",
            "model": "Modulo",
        },
        "origin": { "name": "modulo-bridge" },
    })
    .to_string()
    .into_bytes()
}

/// Home Assistant MQTT discovery payload for a manual refresh button.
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
        "device": {
            "identifiers": [ENTITY_ID],
        },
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

/// Handle one MQTT command: drive the light, then publish the actual state read from the device.
pub async fn handle_command(
    transport: &dyn LightTransport,
    publisher: &dyn StatePublisher,
    payload: &[u8],
) -> Result<()> {
    let Some(on) = parse_command(payload) else {
        warn!(
            payload = %String::from_utf8_lossy(payload),
            "ignoring unknown command"
        );
        return Ok(());
    };
    match transport.set_power(on).await {
        Ok(actual) => {
            publisher
                .publish(TOPIC_STATE, state_payload(actual).to_vec(), true)
                .await?;
            info!(
                requested = if on { "ON" } else { "OFF" },
                state = if actual { "ON" } else { "OFF" },
                "light updated"
            );
            Ok(())
        }
        Err(error) => {
            warn!(%error, "light update failed");
            publisher
                .publish(TOPIC_ERROR, format!("{error:#}").into_bytes(), false)
                .await
                .ok();
            Err(error)
        }
    }
}

/// Handle a refresh request: read the actual device state and publish it.
pub async fn handle_refresh(
    transport: &dyn LightTransport,
    publisher: &dyn StatePublisher,
    payload: &[u8],
) -> Result<()> {
    if payload != PAYLOAD_PRESS.as_bytes() {
        warn!(
            payload = %String::from_utf8_lossy(payload),
            "ignoring unknown refresh payload"
        );
        return Ok(());
    }
    match transport.read_power().await {
        Ok(actual) => {
            publisher
                .publish(TOPIC_STATE, state_payload(actual).to_vec(), true)
                .await?;
            info!(state = if actual { "ON" } else { "OFF" }, "state refreshed");
            Ok(())
        }
        Err(error) => {
            warn!(%error, "state refresh failed");
            publisher
                .publish(TOPIC_ERROR, format!("{error:#}").into_bytes(), false)
                .await
                .ok();
            Err(error)
        }
    }
}

/// Run the MQTT bridge until SIGINT/SIGTERM.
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
            event = eventloop.poll() => match event {
                Ok(Event::Incoming(Packet::ConnAck(_))) => {
                    info!(host = %settings.host, port = settings.port, "MQTT connected");
                    client
                        .subscribe(TOPIC_COMMAND, QoS::AtLeastOnce)
                        .await
                        .context("subscribe to command topic")?;
                    client
                        .subscribe(TOPIC_REFRESH_COMMAND, QoS::AtLeastOnce)
                        .await
                        .context("subscribe to refresh topic")?;
                    publisher
                        .publish(TOPIC_DISCOVERY, discovery_payload(), true)
                        .await
                        .context("publish discovery payload")?;
                    publisher
                        .publish(TOPIC_REFRESH_DISCOVERY, refresh_discovery_payload(), true)
                        .await
                        .context("publish refresh discovery payload")?;
                    publisher
                        .publish(TOPIC_STATUS, PAYLOAD_ONLINE.as_bytes().to_vec(), true)
                        .await
                        .context("publish availability")?;
                }
                Ok(Event::Incoming(Packet::Publish(message))) => {
                    if message.topic == TOPIC_COMMAND {
                        let _ = handle_command(transport.as_ref(), &publisher, &message.payload).await;
                    } else if message.topic == TOPIC_REFRESH_COMMAND {
                        let _ = handle_refresh(transport.as_ref(), &publisher, &message.payload).await;
                    }
                }
                Ok(_) => {}
                Err(error) => {
                    warn!(%error, "MQTT event loop error");
                    tokio::time::sleep(Duration::from_secs(1)).await;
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
