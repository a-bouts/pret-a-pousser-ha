use std::str::FromStr;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use async_trait::async_trait;
use btleplug::api::{
    BDAddr, Central, Characteristic, Manager as _, Peripheral as _, PeripheralProperties,
    ScanFilter, WriteType,
};
use btleplug::platform::{Adapter, Manager, Peripheral};
use tokio::time::{sleep, timeout, Instant};
use tracing::{debug, info, warn};
use uuid::Uuid;

use crate::protocol::{level_byte, LED_CHARACTERISTICS};

const SCAN_TIMEOUT: Duration = Duration::from_secs(10);
const SCAN_POLL: Duration = Duration::from_millis(250);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(10);
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const ATTEMPTS: usize = 2;
const RETRY_BACKOFF: Duration = Duration::from_millis(700);

/// How the bridge talks to the light; implemented by the BLE client and by test fakes.
#[async_trait]
pub trait LightTransport: Send + Sync {
    async fn set_power(&self, on: bool) -> Result<()>;
}

/// How to find the Modulo: an exact address, or a name substring.
#[derive(Debug, Clone)]
pub struct Target {
    address: Option<BDAddr>,
    name: Option<String>,
}

impl Target {
    pub fn new(address: Option<&str>, name: Option<&str>) -> Result<Self> {
        let address = address
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(BDAddr::from_str)
            .transpose()
            .context("invalid MODULO_ADDRESS (expected AA:BB:CC:DD:EE:FF)")?;
        let name = name
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
        if address.is_none() && name.is_none() {
            bail!("set MODULO_ADDRESS or MODULO_NAME");
        }
        Ok(Self { address, name })
    }

    fn matches(&self, properties: &PeripheralProperties) -> bool {
        if let Some(address) = self.address {
            return properties.address == address;
        }
        let Some(name) = &self.name else {
            return false;
        };
        let needle = name.to_lowercase();
        [
            properties.local_name.as_deref(),
            properties.advertisement_name.as_deref(),
        ]
        .into_iter()
        .flatten()
        .any(|candidate| candidate.to_lowercase().contains(&needle))
    }

    #[must_use]
    pub fn describe(&self) -> String {
        match (&self.address, &self.name) {
            (Some(address), _) => format!("address {address}"),
            (None, Some(name)) => format!("name containing {name:?}"),
            (None, None) => "unspecified target".to_owned(),
        }
    }
}

/// One BLE device seen during a scan.
#[derive(Debug, Clone)]
pub struct DeviceInfo {
    pub address: BDAddr,
    pub name: Option<String>,
    pub rssi: Option<i16>,
}

async fn first_adapter() -> Result<Adapter> {
    let manager = Manager::new().await.context("open Bluetooth manager")?;
    manager
        .adapters()
        .await
        .context("list Bluetooth adapters")?
        .into_iter()
        .next()
        .ok_or_else(|| anyhow!("no Bluetooth adapter found"))
}

/// Scan for a fixed duration and return the devices that advertised a name or address.
pub async fn scan_devices(duration: Duration) -> Result<Vec<DeviceInfo>> {
    let adapter = first_adapter().await?;
    adapter
        .start_scan(ScanFilter::default())
        .await
        .context("start BLE scan")?;
    sleep(duration).await;
    let peripherals = adapter.peripherals().await.context("list peripherals");
    adapter.stop_scan().await.ok();

    let mut devices = Vec::new();
    for peripheral in peripherals? {
        let Some(properties) = peripheral.properties().await? else {
            continue;
        };
        devices.push(DeviceInfo {
            address: properties.address,
            name: properties.local_name.or(properties.advertisement_name),
            rssi: properties.rssi,
        });
    }
    devices.sort_by_key(|device| device.address.to_string());
    Ok(devices)
}

/// On-demand BLE client for the Modulo: connect, write both ramps, disconnect.
#[derive(Debug, Clone)]
pub struct ModuloBle {
    target: Target,
}

impl ModuloBle {
    #[must_use]
    pub fn new(target: Target) -> Self {
        Self { target }
    }

    /// Find the Modulo and open a BLE connection.
    pub async fn connect(&self) -> Result<Peripheral> {
        let adapter = first_adapter().await?;
        adapter
            .start_scan(ScanFilter::default())
            .await
            .context("start BLE scan")?;

        let started = Instant::now();
        let found = loop {
            let mut matched = None;
            for peripheral in adapter.peripherals().await? {
                let Some(properties) = peripheral.properties().await? else {
                    continue;
                };
                if self.target.matches(&properties) {
                    matched = Some(peripheral);
                    break;
                }
            }
            if matched.is_some() || started.elapsed() >= SCAN_TIMEOUT {
                break matched;
            }
            sleep(SCAN_POLL).await;
        };
        adapter.stop_scan().await.ok();

        let peripheral =
            found.ok_or_else(|| anyhow!("Modulo not found ({})", self.target.describe()))?;
        info!(address = %peripheral.address(), "connecting to Modulo");
        timeout(CONNECT_TIMEOUT, peripheral.connect())
            .await
            .map_err(|_| anyhow!("BLE connection timed out after {CONNECT_TIMEOUT:?}"))?
            .context("BLE connection failed")?;
        Ok(peripheral)
    }

    /// Apply a power state, retrying once; the connection is always released.
    pub async fn set_power(&self, on: bool) -> Result<()> {
        let mut last_error = None;
        for attempt in 1..=ATTEMPTS {
            match self.once(on).await {
                Ok(()) => return Ok(()),
                Err(error) => {
                    warn!(attempt, %error, "BLE write attempt failed");
                    last_error = Some(error);
                    if attempt < ATTEMPTS {
                        sleep(RETRY_BACKOFF).await;
                    }
                }
            }
        }
        Err(last_error.unwrap_or_else(|| anyhow!("BLE write failed")))
    }

    async fn once(&self, on: bool) -> Result<()> {
        let peripheral = self.connect().await?;
        let result = self.write_ramps(&peripheral, on).await;
        if let Err(error) = peripheral.disconnect().await {
            debug!(%error, "BLE disconnect failed");
        }
        result
    }

    async fn write_ramps(&self, peripheral: &Peripheral, on: bool) -> Result<()> {
        timeout(DISCOVERY_TIMEOUT, peripheral.discover_services())
            .await
            .map_err(|_| anyhow!("GATT discovery timed out after {DISCOVERY_TIMEOUT:?}"))?
            .context("GATT discovery failed")?;

        let characteristics = peripheral.characteristics();
        let value = [level_byte(on)];
        for uuid in LED_CHARACTERISTICS {
            let characteristic = characteristics
                .iter()
                .find(|characteristic| characteristic.uuid == uuid)
                .ok_or_else(|| anyhow!("characteristic {uuid} not found on device"))?;
            timeout(
                WRITE_TIMEOUT,
                peripheral.write(characteristic, &value, WriteType::WithResponse),
            )
            .await
            .map_err(|_| anyhow!("write to {uuid} timed out after {WRITE_TIMEOUT:?}"))?
            .with_context(|| format!("write to {uuid} failed"))?;
            debug!(%uuid, byte = value[0], "ramp written");
        }
        Ok(())
    }
}

#[async_trait]
impl LightTransport for ModuloBle {
    async fn set_power(&self, on: bool) -> Result<()> {
        ModuloBle::set_power(self, on).await
    }
}

/// Print the GATT tree of a connected peripheral.
pub fn dump_services(peripheral: &Peripheral) {
    for service in peripheral.services() {
        println!("service {} primary={}", service.uuid, service.primary);
        for characteristic in &service.characteristics {
            println!(
                "  characteristic {} properties={:?}",
                characteristic.uuid, characteristic.properties
            );
        }
    }
}

/// Find a characteristic on a peripheral whose services have been discovered.
pub fn find_characteristic(peripheral: &Peripheral, uuid: Uuid) -> Result<Characteristic> {
    peripheral
        .characteristics()
        .into_iter()
        .find(|characteristic| characteristic.uuid == uuid)
        .ok_or_else(|| anyhow!("characteristic {uuid} not found"))
}

pub async fn read_characteristic(peripheral: &Peripheral, uuid: Uuid) -> Result<Vec<u8>> {
    let characteristic = find_characteristic(peripheral, uuid)?;
    peripheral
        .read(&characteristic)
        .await
        .with_context(|| format!("read {uuid} failed"))
}

pub async fn write_characteristic(peripheral: &Peripheral, uuid: Uuid, value: &[u8]) -> Result<()> {
    let characteristic = find_characteristic(peripheral, uuid)?;
    peripheral
        .write(&characteristic, value, WriteType::WithResponse)
        .await
        .with_context(|| format!("write {uuid} failed"))
}
