use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use clap::Parser;
use modulo_bridge::ble::{ModuloBle, Target};
use modulo_bridge::bridge;
use modulo_bridge::config::MqttSettings;
use modulo_bridge::init_tracing;

#[derive(Debug, Parser)]
#[command(version, about = "BLE to MQTT bridge for the Prêt à Pousser Modulo")]
struct Args {
    /// BLE address of the Modulo (AA:BB:CC:DD:EE:FF)
    #[arg(long, env = "MODULO_ADDRESS")]
    modulo_address: Option<String>,

    /// BLE name substring, used when no address is configured
    #[arg(long, env = "MODULO_NAME")]
    modulo_name: Option<String>,

    /// Keep the BLE connection open for this many seconds of inactivity (0 = disconnect after each action)
    #[arg(long, env = "MODULO_SESSION_IDLE_SECONDS", default_value_t = 0)]
    session_idle_seconds: u64,

    #[arg(long, env = "MQTT_HOST", default_value = "localhost")]
    mqtt_host: String,

    #[arg(long, env = "MQTT_PORT", default_value_t = 1883)]
    mqtt_port: u16,

    #[arg(long, env = "MQTT_USERNAME")]
    mqtt_username: Option<String>,

    #[arg(long, env = "MQTT_PASSWORD", hide_env_values = true)]
    mqtt_password: Option<String>,

    #[arg(long, env = "MQTT_CLIENT_ID", default_value = "modulo-bridge")]
    mqtt_client_id: String,
}

#[tokio::main]
async fn main() -> Result<()> {
    init_tracing();
    let args = Args::parse();

    let target = Target::new(args.modulo_address.as_deref(), args.modulo_name.as_deref())?;
    let transport = Arc::new(ModuloBle::with_idle(
        target,
        Duration::from_secs(args.session_idle_seconds),
    ));

    let mut settings = MqttSettings::new(args.mqtt_host, args.mqtt_port, args.mqtt_client_id);
    settings.username = args.mqtt_username;
    settings.password = args.mqtt_password;

    bridge::run(settings, transport).await
}
