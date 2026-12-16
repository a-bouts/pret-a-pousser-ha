use std::str::FromStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use async_trait::async_trait;
use btleplug::api::{
    BDAddr, Central, Characteristic, Manager as _, Peripheral as _, PeripheralProperties,
    ScanFilter, WriteType,
};
use btleplug::platform::{Adapter, Manager, Peripheral};
use chrono::Timelike;
use tokio::sync::Mutex;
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

/// Snapshot read from the device (linked ramps).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceState {
    pub level: u8,
    pub schedule: RampSchedule,
}

/// How the bridge talks to the light; implemented by the BLE client and by test fakes.
#[async_trait]
pub trait LightTransport: Send + Sync {
    /// Set both ramps to a level (0-100) and return the actual resulting level.
    async fn set_level(&self, level: u8) -> Result<u8>;
    /// Read the actual level from the device (max of both ramps).
    async fn read_level(&self) -> Result<u8>;
    /// Read the linked schedule (left ramp).
    async fn read_schedule(&self) -> Result<RampSchedule>;
    /// Write the linked schedule to both ramps and return the actual schedule read back.
    async fn set_schedule(&self, schedule: RampSchedule) -> Result<RampSchedule>;
    /// Whether a BLE session to the device is currently open. Never talks to the device.
    fn is_connected(&self) -> bool {
        false
    }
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

#[derive(Default)]
struct Session {
    peripheral: Option<Peripheral>,
    generation: u64,
}

/// On-demand BLE client for the Modulo. Optionally keeps the connection alive for an idle window.
#[derive(Clone)]
pub struct ModuloBle {
    target: Target,
    idle: Duration,
    session: Arc<Mutex<Session>>,
    connected: Arc<AtomicBool>,
}

impl std::fmt::Debug for ModuloBle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModuloBle")
            .field("target", &self.target)
            .field("idle", &self.idle)
            .finish_non_exhaustive()
    }
}

impl ModuloBle {
    #[must_use]
    pub fn new(target: Target) -> Self {
        Self::with_idle(target, Duration::ZERO)
    }

    #[must_use]
    pub fn with_idle(target: Target, idle: Duration) -> Self {
        Self {
            target,
            idle,
            session: Arc::new(Mutex::new(Session::default())),
            connected: Arc::new(AtomicBool::new(false)),
        }
    }

    /// True while a BLE session with the Modulo is open (including the idle window).
    #[must_use]
    pub fn is_connected(&self) -> bool {
        self.connected.load(Ordering::Relaxed)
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
        self.connected.store(true, Ordering::Relaxed);
        Ok(peripheral)
    }

    async fn ensure_connected(&self, session: &mut Session) -> Result<(Peripheral, bool)> {
        if let Some(peripheral) = &session.peripheral {
            match peripheral.is_connected().await {
                Ok(true) => return Ok((peripheral.clone(), false)),
                Ok(false) => {
                    debug!("cached BLE session is disconnected");
                }
                Err(error) => {
                    debug!(%error, "cached BLE session state unknown");
                }
            }
            session.peripheral = None;
            self.connected.store(false, Ordering::Relaxed);
        }
        let peripheral = self.connect().await?;
        session.peripheral = Some(peripheral.clone());
        Ok((peripheral, true))
    }

    async fn ensure_ready(&self, session: &mut Session) -> Result<Peripheral> {
        let (peripheral, is_new) = self.ensure_connected(session).await?;
        discover(&peripheral).await?;
        if is_new {
            self.sync_clock_on(&peripheral).await;
        }
        Ok(peripheral)
    }

    async fn sync_clock_on(&self, peripheral: &Peripheral) {
        let Some(time) = local_daytime_now() else {
            warn!("could not determine local time; skipping device clock sync");
            return;
        };
        match write_uuid_on(peripheral, CLOCK_UUID, &time.to_le_bytes()).await {
            Ok(()) => info!(%time, "device clock synced"),
            Err(error) => warn!(%error, %time, "device clock sync failed"),
        }
    }

    async fn finish_op(&self, session: &mut Session, keep: bool) {
        session.generation = session.generation.wrapping_add(1);
        let generation = session.generation;
        if !keep || self.idle.is_zero() {
            if let Some(peripheral) = session.peripheral.take() {
                disconnect_quietly(&peripheral).await;
            }
            self.connected.store(false, Ordering::Relaxed);
            return;
        }
        let session = Arc::clone(&self.session);
        let connected = Arc::clone(&self.connected);
        let idle = self.idle;
        tokio::spawn(async move {
            sleep(idle).await;
            let mut guard = session.lock().await;
            if guard.generation == generation {
                if let Some(peripheral) = guard.peripheral.take() {
                    info!("closing idle BLE session");
                    disconnect_quietly(&peripheral).await;
                }
                connected.store(false, Ordering::Relaxed);
            }
        });
    }

    async fn drop_session(&self, session: &mut Session) {
        session.peripheral = None;
        session.generation = session.generation.wrapping_add(1);
        self.connected.store(false, Ordering::Relaxed);
    }

    /// Apply a power state (both ramps), retrying once; returns the actual resulting level.
    pub async fn set_power(&self, on: bool) -> Result<bool> {
        let level = if on {
            crate::protocol::LEVEL_ON
        } else {
            crate::protocol::LEVEL_OFF
        };
        let actual = self.set_level(level).await?;
        Ok(actual > 0)
    }

    /// Set both ramps to the same level (0-100). Returns the actual level read back.
    pub async fn set_level(&self, level: u8) -> Result<u8> {
        let level = parse_level(level).map_err(|error| anyhow!(error))?;
        let mut last_error = None;
        for attempt in 1..=ATTEMPTS {
            let mut session = self.session.lock().await;
            let result = async {
                let peripheral = self.ensure_ready(&mut session).await?;
                let value = [level];
                for uuid in LED_CHARACTERISTICS {
                    write_uuid_on(&peripheral, uuid, &value).await?;
                    debug!(%uuid, byte = value[0], "ramp written");
                }
                let left = read_optional_level(&peripheral, RampSide::Left.level_uuid())
                    .await
                    .unwrap_or(0);
                let right = read_optional_level(&peripheral, RampSide::Right.level_uuid())
                    .await
                    .unwrap_or(0);
                Ok::<u8, anyhow::Error>(left.max(right))
            }
            .await;
            match result {
                Ok(actual) => {
                    self.finish_op(&mut session, true).await;
                    return Ok(actual);
                }
                Err(error) => {
                    warn!(attempt, %error, "BLE level write attempt failed");
                    self.drop_session(&mut session).await;
                    last_error = Some(error);
                    if attempt < ATTEMPTS {
                        drop(session);
                        sleep(RETRY_BACKOFF).await;
                    }
                }
            }
        }
        Err(last_error.unwrap_or_else(|| anyhow!("BLE level write failed")))
    }

    /// Read the actual ramp level (max of both ramps).
    pub async fn read_level(&self) -> Result<u8> {
        let mut session = self.session.lock().await;
        let result = async {
            let peripheral = self.ensure_ready(&mut session).await?;
            let left = read_optional_level(&peripheral, RampSide::Left.level_uuid())
                .await
                .unwrap_or(0);
            let right = read_optional_level(&peripheral, RampSide::Right.level_uuid())
                .await
                .unwrap_or(0);
            Ok::<u8, anyhow::Error>(left.max(right))
        }
        .await;
        match &result {
            Ok(_) => self.finish_op(&mut session, true).await,
            Err(_) => self.drop_session(&mut session).await,
        }
        result
    }

    /// Set one ramp to a level (0-100). Writing different values per ramp dissociates them.
    pub async fn set_ramp(&self, side: RampSide, level: u8) -> Result<()> {
        let level = parse_level(level).map_err(|error| anyhow!(error))?;
        let uuid = side.level_uuid();
        let mut last_error = None;
        for attempt in 1..=ATTEMPTS {
            let mut session = self.session.lock().await;
            let result = async {
                let peripheral = self.ensure_ready(&mut session).await?;
                write_uuid_on(&peripheral, uuid, &[level]).await
            }
            .await;
            match result {
                Ok(()) => {
                    self.finish_op(&mut session, true).await;
                    return Ok(());
                }
                Err(error) => {
                    warn!(attempt, %error, "BLE write attempt failed");
                    self.drop_session(&mut session).await;
                    last_error = Some(error);
                    if attempt < ATTEMPTS {
                        drop(session);
                        sleep(RETRY_BACKOFF).await;
                    }
                }
            }
        }
        Err(last_error.unwrap_or_else(|| anyhow!("BLE write failed")))
    }

    /// Read the actual power state from the two ramp levels.
    pub async fn read_power(&self) -> Result<bool> {
        Ok(self.read_level().await? > 0)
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
    pub async fn read_schedule_side(&self, side: RampSide) -> Result<RampSchedule> {
        let start = self.read_uuid(side.schedule_start_uuid()).await?;
        let end = self.read_uuid(side.schedule_end_uuid()).await?;
        Ok(RampSchedule {
            start: DayTime::from_le_bytes(&start).map_err(|error| anyhow!(error))?,
            end: DayTime::from_le_bytes(&end).map_err(|error| anyhow!(error))?,
        })
    }

    /// Read the linked schedule (left ramp).
    pub async fn read_schedule(&self) -> Result<RampSchedule> {
        self.read_schedule_side(RampSide::Left).await
    }

    /// Write the schedule of one ramp (start then end).
    pub async fn set_schedule_side(&self, side: RampSide, schedule: RampSchedule) -> Result<()> {
        self.write_uuid(side.schedule_start_uuid(), &schedule.start.to_le_bytes())
            .await?;
        self.write_uuid(side.schedule_end_uuid(), &schedule.end.to_le_bytes())
            .await
    }

    /// Write the same schedule to both ramps (linked) and return the actual schedule read back.
    pub async fn set_schedule(&self, schedule: RampSchedule) -> Result<RampSchedule> {
        let mut last_error = None;
        for attempt in 1..=ATTEMPTS {
            let mut session = self.session.lock().await;
            let result = async {
                let peripheral = self.ensure_ready(&mut session).await?;
                for side in [RampSide::Left, RampSide::Right] {
                    write_uuid_on(
                        &peripheral,
                        side.schedule_start_uuid(),
                        &schedule.start.to_le_bytes(),
                    )
                    .await?;
                    write_uuid_on(
                        &peripheral,
                        side.schedule_end_uuid(),
                        &schedule.end.to_le_bytes(),
                    )
                    .await?;
                }
                let start =
                    read_characteristic(&peripheral, RampSide::Left.schedule_start_uuid()).await?;
                let end =
                    read_characteristic(&peripheral, RampSide::Left.schedule_end_uuid()).await?;
                Ok::<RampSchedule, anyhow::Error>(RampSchedule {
                    start: DayTime::from_le_bytes(&start).map_err(|error| anyhow!(error))?,
                    end: DayTime::from_le_bytes(&end).map_err(|error| anyhow!(error))?,
                })
            }
            .await;
            match result {
                Ok(actual) => {
                    self.finish_op(&mut session, true).await;
                    return Ok(actual);
                }
                Err(error) => {
                    warn!(attempt, %error, "BLE schedule write attempt failed");
                    self.drop_session(&mut session).await;
                    last_error = Some(error);
                    if attempt < ATTEMPTS {
                        drop(session);
                        sleep(RETRY_BACKOFF).await;
                    }
                }
            }
        }
        Err(last_error.unwrap_or_else(|| anyhow!("BLE schedule write failed")))
    }

    /// Read a decoded snapshot of the known characteristics.
    pub async fn read_status(&self) -> Result<DeviceStatus> {
        let mut session = self.session.lock().await;
        let result = async {
            let peripheral = self.ensure_ready(&mut session).await?;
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
        match &result {
            Ok(_) => self.finish_op(&mut session, true).await,
            Err(_) => self.drop_session(&mut session).await,
        }
        result
    }

    async fn read_uuid(&self, uuid: Uuid) -> Result<Vec<u8>> {
        let mut last_error = None;
        for attempt in 1..=ATTEMPTS {
            let mut session = self.session.lock().await;
            let result = async {
                let peripheral = self.ensure_ready(&mut session).await?;
                read_characteristic(&peripheral, uuid).await
            }
            .await;
            match result {
                Ok(value) => {
                    self.finish_op(&mut session, true).await;
                    return Ok(value);
                }
                Err(error) => {
                    warn!(attempt, %error, "BLE read attempt failed");
                    self.drop_session(&mut session).await;
                    last_error = Some(error);
                    if attempt < ATTEMPTS {
                        drop(session);
                        sleep(RETRY_BACKOFF).await;
                    }
                }
            }
        }
        Err(last_error.unwrap_or_else(|| anyhow!("BLE read failed")))
    }

    async fn write_uuid(&self, uuid: Uuid, value: &[u8]) -> Result<()> {
        let mut last_error = None;
        for attempt in 1..=ATTEMPTS {
            let mut session = self.session.lock().await;
            let result = async {
                let peripheral = self.ensure_ready(&mut session).await?;
                write_uuid_on(&peripheral, uuid, value).await
            }
            .await;
            match result {
                Ok(()) => {
                    self.finish_op(&mut session, true).await;
                    return Ok(());
                }
                Err(error) => {
                    warn!(attempt, %error, "BLE write attempt failed");
                    self.drop_session(&mut session).await;
                    last_error = Some(error);
                    if attempt < ATTEMPTS {
                        drop(session);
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
    async fn set_level(&self, level: u8) -> Result<u8> {
        ModuloBle::set_level(self, level).await
    }

    async fn read_level(&self) -> Result<u8> {
        ModuloBle::read_level(self).await
    }

    async fn read_schedule(&self) -> Result<RampSchedule> {
        ModuloBle::read_schedule(self).await
    }

    async fn set_schedule(&self, schedule: RampSchedule) -> Result<RampSchedule> {
        ModuloBle::set_schedule(self, schedule).await
    }

    fn is_connected(&self) -> bool {
        ModuloBle::is_connected(self)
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

fn local_daytime_now() -> Option<DayTime> {
    let now = chrono::Local::now();
    let seconds = now.num_seconds_from_midnight();
    DayTime::from_seconds(seconds).ok()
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
