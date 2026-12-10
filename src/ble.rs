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

use crate::protocol::{
    parse_level, DayTime, DeviceStatus, RampSchedule, RampSide, CLOCK_UUID, LED_CHARACTERISTICS,
    SCHEDULE_LEFT_END_UUID, SCHEDULE_LEFT_START_UUID, SCHEDULE_RIGHT_END_UUID,
    SCHEDULE_RIGHT_START_UUID, UNKNOWN_F3_UUID, UNKNOWN_F4_UUID, UNKNOWN_FFB_UUID,
    UNKNOWN_FFC_UUID,
};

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

/// On-demand BLE client for the Modulo: connect, operate, disconnect.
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

    /// Apply a power state (both ramps), retrying once; the connection is always released.
    pub async fn set_power(&self, on: bool) -> Result<()> {
        let level = if on {
            crate::protocol::LEVEL_ON
        } else {
            crate::protocol::LEVEL_OFF
        };
        self.set_level(level).await
    }

    /// Set both ramps to the same level (0-100). Values are written as-is.
    pub async fn set_level(&self, level: u8) -> Result<()> {
        let level = parse_level(level).map_err(|error| anyhow!(error))?;
        let mut last_error = None;
        for attempt in 1..=ATTEMPTS {
            match self.once_write_both(level).await {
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

    /// Set one ramp to a level (0-100). Writing different values per ramp dissociates them.
    pub async fn set_ramp(&self, side: RampSide, level: u8) -> Result<()> {
        let level = parse_level(level).map_err(|error| anyhow!(error))?;
        let uuid = side.level_uuid();
        let mut last_error = None;
        for attempt in 1..=ATTEMPTS {
            match self.once_write_one(uuid, &[level]).await {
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

    /// Read the device clock (seconds since midnight).
    pub async fn read_clock(&self) -> Result<DayTime> {
        let bytes = self.read_uuid(CLOCK_UUID).await?;
        DayTime::from_le_bytes(&bytes).map_err(|error| anyhow!(error))
    }

    /// Write the device clock (seconds since midnight). The vendor app resyncs it on connect.
    pub async fn set_clock(&self, time: DayTime) -> Result<()> {
        self.write_uuid(CLOCK_UUID, &time.to_le_bytes()).await
    }

    /// Read the schedule of one ramp.
    pub async fn read_schedule(&self, side: RampSide) -> Result<RampSchedule> {
        let start = self.read_uuid(side.schedule_start_uuid()).await?;
        let end = self.read_uuid(side.schedule_end_uuid()).await?;
        Ok(RampSchedule {
            start: DayTime::from_le_bytes(&start).map_err(|error| anyhow!(error))?,
            end: DayTime::from_le_bytes(&end).map_err(|error| anyhow!(error))?,
        })
    }

    /// Write the schedule of one ramp (start then end).
    pub async fn set_schedule(&self, side: RampSide, schedule: RampSchedule) -> Result<()> {
        self.write_uuid(side.schedule_start_uuid(), &schedule.start.to_le_bytes())
            .await?;
        self.write_uuid(side.schedule_end_uuid(), &schedule.end.to_le_bytes())
            .await
    }

    /// Read a decoded snapshot of the known characteristics.
    pub async fn read_status(&self) -> Result<DeviceStatus> {
        let peripheral = self.connect().await?;
        let result = async {
            discover(&peripheral).await?;
            let clock = read_optional_time(&peripheral, CLOCK_UUID).await;
            let left_level = read_optional_level(&peripheral, RampSide::Left.level_uuid()).await;
            let right_level = read_optional_level(&peripheral, RampSide::Right.level_uuid()).await;
            let left_schedule = read_optional_schedule(
                &peripheral,
                SCHEDULE_LEFT_START_UUID,
                SCHEDULE_LEFT_END_UUID,
            )
            .await;
            let right_schedule = read_optional_schedule(
                &peripheral,
                SCHEDULE_RIGHT_START_UUID,
                SCHEDULE_RIGHT_END_UUID,
            )
            .await;
            let unknown_f3 = read_characteristic(&peripheral, UNKNOWN_F3_UUID).await.ok();
            let unknown_f4 = read_characteristic(&peripheral, UNKNOWN_F4_UUID).await.ok();
            let unknown_ffb = read_characteristic(&peripheral, UNKNOWN_FFB_UUID)
                .await
                .ok();
            let unknown_ffc = read_characteristic(&peripheral, UNKNOWN_FFC_UUID)
                .await
                .ok();
            Ok(DeviceStatus {
                clock,
                left_level,
                right_level,
                left_schedule,
                right_schedule,
                unknown_f3,
                unknown_f4,
                unknown_ffb,
                unknown_ffc,
            })
        }
        .await;
        disconnect_quietly(&peripheral).await;
        result
    }

    async fn once_write_both(&self, level: u8) -> Result<()> {
        let peripheral = self.connect().await?;
        let result = async {
            discover(&peripheral).await?;
            let value = [level];
            for uuid in LED_CHARACTERISTICS {
                write_uuid_on(&peripheral, uuid, &value).await?;
                debug!(%uuid, byte = value[0], "ramp written");
            }
            Ok(())
        }
        .await;
        disconnect_quietly(&peripheral).await;
        result
    }

    async fn once_write_one(&self, uuid: Uuid, value: &[u8]) -> Result<()> {
        let peripheral = self.connect().await?;
        let result = async {
            discover(&peripheral).await?;
            write_uuid_on(&peripheral, uuid, value).await
        }
        .await;
        disconnect_quietly(&peripheral).await;
        result
    }

    async fn read_uuid(&self, uuid: Uuid) -> Result<Vec<u8>> {
        let peripheral = self.connect().await?;
        let result = async {
            discover(&peripheral).await?;
            read_characteristic(&peripheral, uuid).await
        }
        .await;
        disconnect_quietly(&peripheral).await;
        result
    }

    async fn write_uuid(&self, uuid: Uuid, value: &[u8]) -> Result<()> {
        let mut last_error = None;
        for attempt in 1..=ATTEMPTS {
            let peripheral = match self.connect().await {
                Ok(peripheral) => peripheral,
                Err(error) => {
                    warn!(attempt, %error, "BLE connect attempt failed");
                    last_error = Some(error);
                    if attempt < ATTEMPTS {
                        sleep(RETRY_BACKOFF).await;
                    }
                    continue;
                }
            };
            let result = async {
                discover(&peripheral).await?;
                write_uuid_on(&peripheral, uuid, value).await
            }
            .await;
            disconnect_quietly(&peripheral).await;
            match result {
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
}

#[async_trait]
impl LightTransport for ModuloBle {
    async fn set_power(&self, on: bool) -> Result<()> {
        ModuloBle::set_power(self, on).await
    }
}

async fn discover(peripheral: &Peripheral) -> Result<()> {
    timeout(DISCOVERY_TIMEOUT, peripheral.discover_services())
        .await
        .map_err(|_| anyhow!("GATT discovery timed out after {DISCOVERY_TIMEOUT:?}"))?
        .context("GATT discovery failed")
}

async fn disconnect_quietly(peripheral: &Peripheral) {
    if let Err(error) = peripheral.disconnect().await {
        debug!(%error, "BLE disconnect failed");
    }
}

async fn read_optional_time(peripheral: &Peripheral, uuid: Uuid) -> Option<DayTime> {
    let bytes = read_characteristic(peripheral, uuid).await.ok()?;
    DayTime::from_le_bytes(&bytes).ok()
}

async fn read_optional_level(peripheral: &Peripheral, uuid: Uuid) -> Option<u8> {
    let bytes = read_characteristic(peripheral, uuid).await.ok()?;
    let value = *bytes.first()?;
    parse_level(value).ok()
}

async fn read_optional_schedule(
    peripheral: &Peripheral,
    start_uuid: Uuid,
    end_uuid: Uuid,
) -> Option<RampSchedule> {
    let start = read_characteristic(peripheral, start_uuid).await.ok()?;
    let end = read_characteristic(peripheral, end_uuid).await.ok()?;
    Some(RampSchedule {
        start: DayTime::from_le_bytes(&start).ok()?,
        end: DayTime::from_le_bytes(&end).ok()?,
    })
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
    write_uuid_on(peripheral, uuid, value).await
}

async fn write_uuid_on(peripheral: &Peripheral, uuid: Uuid, value: &[u8]) -> Result<()> {
    let characteristic = find_characteristic(peripheral, uuid)?;
    timeout(
        WRITE_TIMEOUT,
        peripheral.write(&characteristic, value, WriteType::WithResponse),
    )
    .await
    .map_err(|_| anyhow!("write to {uuid} timed out after {WRITE_TIMEOUT:?}"))?
    .with_context(|| format!("write to {uuid} failed"))
}
