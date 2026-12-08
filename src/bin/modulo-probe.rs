use std::time::Duration;

use anyhow::{bail, Context, Result};
use btleplug::api::Peripheral as _;
use btleplug::platform::Peripheral;
use clap::{Parser, Subcommand};
use modulo_bridge::ble::{self, ModuloBle, Target};
use modulo_bridge::init_tracing;
use uuid::Uuid;

#[derive(Debug, Parser)]
#[command(version, about = "BLE probe for the Prêt à Pousser Modulo")]
struct Args {
    /// BLE address of the Modulo (AA:BB:CC:DD:EE:FF)
    #[arg(long, env = "MODULO_ADDRESS", global = true)]
    address: Option<String>,

    /// BLE name substring, used when no address is configured
    #[arg(long, env = "MODULO_NAME", global = true)]
    name: Option<String>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// List nearby BLE devices
    Scan {
        #[arg(long, default_value_t = 8)]
        seconds: u64,
    },
    /// Connect and print the GATT tree
    Dump,
    /// Write 0x64 to both LED ramps
    On,
    /// Write 0x00 to both LED ramps
    Off,
    /// Read a characteristic and print the bytes in hex
    Read { uuid: String },
    /// Write raw bytes to one characteristic, e.g. `write <uuid> 32`
    Write { uuid: String, value: String },
}

#[tokio::main]
async fn main() -> Result<()> {
    init_tracing();
    let args = Args::parse();
    let address = args.address.as_deref();
    let name = args.name.as_deref();

    match args.command {
        Command::Scan { seconds } => {
            let devices = ble::scan_devices(Duration::from_secs(seconds)).await?;
            if devices.is_empty() {
                println!("no BLE device found");
                return Ok(());
            }
            for device in devices {
                let name = device.name.unwrap_or_else(|| "?".to_owned());
                let rssi = device
                    .rssi
                    .map_or_else(|| "?".to_owned(), |value| value.to_string());
                println!("{}\t{name}\trssi={rssi}", device.address);
            }
            Ok(())
        }
        Command::On => power(address, name, true).await,
        Command::Off => power(address, name, false).await,
        Command::Dump => {
            let peripheral = connect(address, name).await?;
            ble::dump_services(&peripheral);
            disconnect(&peripheral).await;
            Ok(())
        }
        Command::Read { uuid } => {
            let uuid = parse_uuid(&uuid)?;
            let peripheral = connect(address, name).await?;
            let result = ble::read_characteristic(&peripheral, uuid).await;
            disconnect(&peripheral).await;
            let value = result?;
            println!("{uuid}: {}", to_hex(&value));
            Ok(())
        }
        Command::Write { uuid, value } => {
            let uuid = parse_uuid(&uuid)?;
            let bytes = parse_hex(&value)?;
            let peripheral = connect(address, name).await?;
            let result = ble::write_characteristic(&peripheral, uuid, &bytes).await;
            disconnect(&peripheral).await;
            result?;
            println!("{uuid}: wrote {}", to_hex(&bytes));
            Ok(())
        }
    }
}

async fn power(address: Option<&str>, name: Option<&str>, on: bool) -> Result<()> {
    let target = Target::new(address, name)?;
    ModuloBle::new(target).set_power(on).await?;
    println!("modulo {}", if on { "ON" } else { "OFF" });
    Ok(())
}

async fn connect(address: Option<&str>, name: Option<&str>) -> Result<Peripheral> {
    let target = Target::new(address, name)?;
    let peripheral = ModuloBle::new(target).connect().await?;
    peripheral
        .discover_services_with_timeout(Duration::from_secs(10))
        .await
        .context("GATT discovery failed")?;
    Ok(peripheral)
}

async fn disconnect(peripheral: &Peripheral) {
    if let Err(error) = peripheral.disconnect().await {
        eprintln!("warning: BLE disconnect failed: {error}");
    }
}

fn parse_uuid(value: &str) -> Result<Uuid> {
    Uuid::parse_str(value).with_context(|| format!("invalid characteristic UUID {value:?}"))
}

fn parse_hex(value: &str) -> Result<Vec<u8>> {
    let cleaned = value.trim().trim_start_matches("0x");
    let cleaned: String = cleaned
        .chars()
        .filter(|character| !matches!(character, ' ' | ':' | ',' | '-'))
        .collect();
    if cleaned.is_empty() || cleaned.len() % 2 != 0 {
        bail!("invalid hex payload {value:?}");
    }
    (0..cleaned.len())
        .step_by(2)
        .map(|index| {
            u8::from_str_radix(&cleaned[index..index + 2], 16)
                .with_context(|| format!("invalid hex payload {value:?}"))
        })
        .collect()
}

fn to_hex(value: &[u8]) -> String {
    value
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}
