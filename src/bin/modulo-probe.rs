use std::time::Duration;

use anyhow::{Context, Result};
use btleplug::api::Peripheral as _;
use btleplug::platform::Peripheral;
use clap::{Parser, Subcommand, ValueEnum};
use modulo_bridge::ble::{self, ModuloBle, Target};
use modulo_bridge::init_tracing;
use modulo_bridge::protocol::{
    parse_hex, parse_level, to_hex, DayTime, DeviceStatus, RampSchedule, RampSide, CLOCK_UUID,
    LED_LEFT_UUID, LED_RIGHT_UUID, SCHEDULE_LEFT_END_UUID, SCHEDULE_LEFT_START_UUID,
    SCHEDULE_RIGHT_END_UUID, SCHEDULE_RIGHT_START_UUID, UNKNOWN_F3_UUID, UNKNOWN_F4_UUID,
    UNKNOWN_FFB_UUID, UNKNOWN_FFC_UUID,
};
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

#[derive(Debug, Clone, Copy, ValueEnum)]
enum RampArg {
    Left,
    Right,
}

impl From<RampArg> for RampSide {
    fn from(value: RampArg) -> Self {
        match value {
            RampArg::Left => Self::Left,
            RampArg::Right => Self::Right,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ScheduleTarget {
    Left,
    Right,
    Both,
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
    /// Read and decode known Modulo characteristics
    Status,
    /// Write 0x64 to both LED ramps
    On,
    /// Write 0x00 to both LED ramps
    Off,
    /// Set both ramps to the same level (0-100)
    Level { level: u8 },
    /// Set one ramp level (0-100); different values dissociate the ramps
    Ramp { side: RampArg, level: u8 },
    /// Read or set the device clock (seconds since midnight, local time)
    Clock {
        #[command(subcommand)]
        action: Option<ClockAction>,
    },
    /// Read or set per-ramp lighting schedules
    Schedule {
        #[command(subcommand)]
        action: Option<ScheduleAction>,
    },
    /// Read a characteristic and print the bytes in hex
    Read { uuid: String },
    /// Write raw bytes to one characteristic, e.g. `write <uuid> 32`
    Write { uuid: String, value: String },
}

#[derive(Debug, Subcommand)]
enum ClockAction {
    /// Write the device clock (HH:MM[:SS] or raw seconds since midnight)
    Set { value: String },
}

#[derive(Debug, Subcommand)]
enum ScheduleAction {
    /// Write a schedule (HH:MM[:SS] or raw seconds since midnight)
    Set {
        target: ScheduleTarget,
        start: String,
        end: String,
    },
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
        Command::Level { level } => {
            let target = make_target(address, name)?;
            let level = parse_level(level).map_err(|error| anyhow::anyhow!(error))?;
            ModuloBle::new(target).set_level(level).await?;
            println!("level {level}");
            Ok(())
        }
        Command::Ramp { side, level } => {
            let target = make_target(address, name)?;
            let level = parse_level(level).map_err(|error| anyhow::anyhow!(error))?;
            let side = RampSide::from(side);
            ModuloBle::new(target).set_ramp(side, level).await?;
            println!("{side} level {level}");
            Ok(())
        }
        Command::Clock { action } => {
            let ble = ModuloBle::new(make_target(address, name)?);
            match action {
                None => {
                    let clock = ble.read_clock().await?;
                    println!("clock: {clock} ({}s)", clock.as_seconds());
                    Ok(())
                }
                Some(ClockAction::Set { value }) => {
                    let time = parse_day_time(&value)?;
                    ble.set_clock(time).await?;
                    println!("clock set to {time} ({}s)", time.as_seconds());
                    Ok(())
                }
            }
        }
        Command::Schedule { action } => {
            let ble = ModuloBle::new(make_target(address, name)?);
            match action {
                None => {
                    let left = ble.read_schedule_side(RampSide::Left).await?;
                    let right = ble.read_schedule_side(RampSide::Right).await?;
                    print_schedule("left", left);
                    print_schedule("right", right);
                    Ok(())
                }
                Some(ScheduleAction::Set { target, start, end }) => {
                    let schedule = RampSchedule {
                        start: parse_day_time(&start)?,
                        end: parse_day_time(&end)?,
                    };
                    match target {
                        ScheduleTarget::Left => {
                            ble.set_schedule_side(RampSide::Left, schedule).await?;
                            print_schedule("left", schedule);
                        }
                        ScheduleTarget::Right => {
                            ble.set_schedule_side(RampSide::Right, schedule).await?;
                            print_schedule("right", schedule);
                        }
                        ScheduleTarget::Both => {
                            ble.set_schedule_side(RampSide::Left, schedule).await?;
                            ble.set_schedule_side(RampSide::Right, schedule).await?;
                            print_schedule("left", schedule);
                            print_schedule("right", schedule);
                        }
                    }
                    Ok(())
                }
            }
        }
        Command::Status => {
            let ble = ModuloBle::new(make_target(address, name)?);
            let status = ble.read_status().await?;
            print_status(&status);
            Ok(())
        }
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
            let bytes = parse_hex(&value).map_err(|error| anyhow::anyhow!(error))?;
            let peripheral = connect(address, name).await?;
            let result = ble::write_characteristic(&peripheral, uuid, &bytes).await;
            disconnect(&peripheral).await;
            result?;
            println!("{uuid}: wrote {}", to_hex(&bytes));
            Ok(())
        }
    }
}

fn print_status(status: &DeviceStatus) {
    print_optional_time("clock", CLOCK_UUID, status.clock);
    print_optional_level("left", LED_LEFT_UUID, status.left_level);
    print_optional_level("right", LED_RIGHT_UUID, status.right_level);
    print_optional_schedule(
        "left schedule",
        SCHEDULE_LEFT_START_UUID,
        SCHEDULE_LEFT_END_UUID,
        status.left_schedule,
    );
    print_optional_schedule(
        "right schedule",
        SCHEDULE_RIGHT_START_UUID,
        SCHEDULE_RIGHT_END_UUID,
        status.right_schedule,
    );
    print_optional_raw("f3", UNKNOWN_F3_UUID, status.unknown_f3.as_deref());
    print_optional_raw("f4", UNKNOWN_F4_UUID, status.unknown_f4.as_deref());
    print_optional_raw("ffb", UNKNOWN_FFB_UUID, status.unknown_ffb.as_deref());
    print_optional_raw("ffc", UNKNOWN_FFC_UUID, status.unknown_ffc.as_deref());
}

fn print_optional_time(label: &str, uuid: Uuid, value: Option<DayTime>) {
    match value {
        Some(time) => println!("{label} ({uuid}): {time} ({}s)", time.as_seconds()),
        None => println!("{label} ({uuid}): <unreadable>"),
    }
}

fn print_optional_level(label: &str, uuid: Uuid, value: Option<u8>) {
    match value {
        Some(level) => println!("{label} level ({uuid}): {level}"),
        None => println!("{label} level ({uuid}): <unreadable>"),
    }
}

fn print_optional_schedule(label: &str, start: Uuid, end: Uuid, value: Option<RampSchedule>) {
    match value {
        Some(schedule) => println!(
            "{label} ({start} / {end}): {} - {} ({}s-{}s)",
            schedule.start,
            schedule.end,
            schedule.start.as_seconds(),
            schedule.end.as_seconds()
        ),
        None => println!("{label} ({start} / {end}): <unreadable>"),
    }
}

fn print_optional_raw(label: &str, uuid: Uuid, value: Option<&[u8]>) {
    match value {
        Some(bytes) => println!("{label} ({uuid}): {}", to_hex(bytes)),
        None => println!("{label} ({uuid}): <unreadable>"),
    }
}

fn print_schedule(label: &str, schedule: RampSchedule) {
    println!(
        "{label} schedule: {} - {} ({}s-{}s)",
        schedule.start,
        schedule.end,
        schedule.start.as_seconds(),
        schedule.end.as_seconds()
    );
}

fn parse_day_time(value: &str) -> Result<DayTime> {
    let trimmed = value.trim();
    if trimmed.chars().all(|character| character.is_ascii_digit()) {
        let seconds: u32 = trimmed
            .parse()
            .with_context(|| format!("invalid seconds value {value:?}"))?;
        return DayTime::from_seconds(seconds).map_err(|error| anyhow::anyhow!(error));
    }
    trimmed
        .parse::<DayTime>()
        .map_err(|error| anyhow::anyhow!(error))
}

async fn power(address: Option<&str>, name: Option<&str>, on: bool) -> Result<()> {
    let target = make_target(address, name)?;
    ModuloBle::new(target).set_power(on).await?;
    println!("modulo {}", if on { "ON" } else { "OFF" });
    Ok(())
}

fn make_target(address: Option<&str>, name: Option<&str>) -> Result<Target> {
    Target::new(address, name)
}

async fn connect(address: Option<&str>, name: Option<&str>) -> Result<Peripheral> {
    let target = make_target(address, name)?;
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
