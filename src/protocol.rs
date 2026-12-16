use std::fmt;
use std::str::FromStr;

use uuid::Uuid;

/// GATT service exposed by the Modulo light.
pub const SERVICE_UUID: Uuid = Uuid::from_u128(0xc9d9bff1_324c_4b79_bbaf_8a473e6540ec);

/// Device clock characteristic (seconds since midnight, uint32 LE).
pub const CLOCK_UUID: Uuid = Uuid::from_u128(0xc9d9bff2_324c_4b79_bbaf_8a473e6540ec);
/// Unknown characteristic (observed constant 0xC3).
pub const UNKNOWN_F3_UUID: Uuid = Uuid::from_u128(0xc9d9bff3_324c_4b79_bbaf_8a473e6540ec);
/// Unknown characteristic (observed constant 0xC3).
pub const UNKNOWN_F4_UUID: Uuid = Uuid::from_u128(0xc9d9bff4_324c_4b79_bbaf_8a473e6540ec);
/// Left LED ramp intensity characteristic (0-100).
pub const LED_LEFT_UUID: Uuid = Uuid::from_u128(0xc9d9bff5_324c_4b79_bbaf_8a473e6540ec);
/// Right LED ramp intensity characteristic (0-100).
pub const LED_RIGHT_UUID: Uuid = Uuid::from_u128(0xc9d9bff6_324c_4b79_bbaf_8a473e6540ec);
/// Left ramp schedule start (seconds since midnight, uint32 LE).
pub const SCHEDULE_LEFT_START_UUID: Uuid = Uuid::from_u128(0xc9d9bff7_324c_4b79_bbaf_8a473e6540ec);
/// Right ramp schedule start (seconds since midnight, uint32 LE).
pub const SCHEDULE_RIGHT_START_UUID: Uuid = Uuid::from_u128(0xc9d9bff8_324c_4b79_bbaf_8a473e6540ec);
/// Left ramp schedule end (seconds since midnight, uint32 LE).
pub const SCHEDULE_LEFT_END_UUID: Uuid = Uuid::from_u128(0xc9d9bff9_324c_4b79_bbaf_8a473e6540ec);
/// Right ramp schedule end (seconds since midnight, uint32 LE).
pub const SCHEDULE_RIGHT_END_UUID: Uuid = Uuid::from_u128(0xc9d9bffa_324c_4b79_bbaf_8a473e6540ec);
/// Unknown read-only characteristic (observed constant 0x06).
pub const UNKNOWN_FFB_UUID: Uuid = Uuid::from_u128(0xc9d9bffb_324c_4b79_bbaf_8a473e6540ec);
/// Unknown characteristic (observed constant 0x00000000).
pub const UNKNOWN_FFC_UUID: Uuid = Uuid::from_u128(0xc9d9bffc_324c_4b79_bbaf_8a473e6540ec);

/// Both LED ramp characteristics, in left/right order.
pub const LED_CHARACTERISTICS: [Uuid; 2] = [LED_LEFT_UUID, LED_RIGHT_UUID];

/// All known characteristics in GATT order, for status reads.
pub const STATUS_CHARACTERISTICS: [Uuid; 11] = [
    CLOCK_UUID,
    UNKNOWN_F3_UUID,
    UNKNOWN_F4_UUID,
    LED_LEFT_UUID,
    LED_RIGHT_UUID,
    SCHEDULE_LEFT_START_UUID,
    SCHEDULE_RIGHT_START_UUID,
    SCHEDULE_LEFT_END_UUID,
    SCHEDULE_RIGHT_END_UUID,
    UNKNOWN_FFB_UUID,
    UNKNOWN_FFC_UUID,
];

/// Value written to turn a ramp fully on (100).
pub const LEVEL_ON: u8 = 0x64;
/// Value written to turn a ramp off.
pub const LEVEL_OFF: u8 = 0x00;

/// Maximum ramp level (percent).
pub const LEVEL_MAX: u8 = 100;
/// Number of seconds in a day.
pub const DAY_SECONDS: u32 = 24 * 60 * 60;

/// Named intensity levels exposed to Home Assistant.
pub const INTENSITY_OFF: &str = "eteint";
pub const INTENSITY_LOW: &str = "faible";
pub const INTENSITY_MEDIUM: &str = "moyen";
pub const INTENSITY_HIGH: &str = "intense";
pub const INTENSITY_OPTIONS: [&str; 4] = [
    INTENSITY_OFF,
    INTENSITY_LOW,
    INTENSITY_MEDIUM,
    INTENSITY_HIGH,
];

/// Byte written to a LED characteristic for the requested power state.
#[must_use]
pub const fn level_byte(on: bool) -> u8 {
    if on {
        LEVEL_ON
    } else {
        LEVEL_OFF
    }
}

/// Validate a ramp level (0-100 percent).
pub fn parse_level(value: u8) -> Result<u8, String> {
    if value > LEVEL_MAX {
        Err(format!("level {value} is out of range (0-100)"))
    } else {
        Ok(value)
    }
}

/// Map a named intensity to a ramp level (0-100).
#[must_use]
pub fn intensity_to_level(name: &str) -> Option<u8> {
    match name.trim().to_ascii_lowercase().as_str() {
        INTENSITY_OFF => Some(0),
        INTENSITY_LOW => Some(25),
        INTENSITY_MEDIUM => Some(50),
        INTENSITY_HIGH => Some(100),
        _ => None,
    }
}

/// Map a ramp level (0-100) to the closest named intensity.
#[must_use]
pub fn level_to_intensity(level: u8) -> &'static str {
    match level {
        0 => INTENSITY_OFF,
        1..=37 => INTENSITY_LOW,
        38..=74 => INTENSITY_MEDIUM,
        _ => INTENSITY_HIGH,
    }
}

/// A time of day represented as seconds since midnight.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DayTime {
    seconds: u32,
}

impl DayTime {
    /// Create a time from seconds since midnight.
    pub fn from_seconds(seconds: u32) -> Result<Self, String> {
        if seconds >= DAY_SECONDS {
            return Err(format!(
                "seconds since midnight {seconds} is out of range (0-{})",
                DAY_SECONDS - 1
            ));
        }
        Ok(Self { seconds })
    }

    /// Decode a 4-byte little-endian seconds-since-midnight value.
    pub fn from_le_bytes(bytes: &[u8]) -> Result<Self, String> {
        let array: [u8; 4] = bytes
            .try_into()
            .map_err(|_| format!("expected 4 bytes for a day time, got {}", bytes.len()))?;
        Self::from_seconds(u32::from_le_bytes(array))
    }

    /// Encode as a 4-byte little-endian seconds-since-midnight value.
    #[must_use]
    pub const fn to_le_bytes(self) -> [u8; 4] {
        self.seconds.to_le_bytes()
    }

    /// Seconds since midnight.
    #[must_use]
    pub const fn as_seconds(self) -> u32 {
        self.seconds
    }

    /// Hour component (0-23).
    #[must_use]
    pub const fn hour(self) -> u32 {
        self.seconds / 3600
    }

    /// Minute component (0-59).
    #[must_use]
    pub const fn minute(self) -> u32 {
        (self.seconds % 3600) / 60
    }

    /// Second component (0-59).
    #[must_use]
    pub const fn second(self) -> u32 {
        self.seconds % 60
    }
}

impl fmt::Display for DayTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:02}:{:02}:{:02}",
            self.hour(),
            self.minute(),
            self.second()
        )
    }
}

impl FromStr for DayTime {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let parts: Vec<&str> = value.trim().split(':').collect();
        let (hour, minute, second) = match parts.as_slice() {
            [hour, minute] => (
                hour.parse::<u32>()
                    .map_err(|_| format!("invalid hour in time {value:?}"))?,
                minute
                    .parse::<u32>()
                    .map_err(|_| format!("invalid minute in time {value:?}"))?,
                0_u32,
            ),
            [hour, minute, second] => (
                hour.parse::<u32>()
                    .map_err(|_| format!("invalid hour in time {value:?}"))?,
                minute
                    .parse::<u32>()
                    .map_err(|_| format!("invalid minute in time {value:?}"))?,
                second
                    .parse::<u32>()
                    .map_err(|_| format!("invalid second in time {value:?}"))?,
            ),
            _ => {
                return Err(format!(
                    "invalid time {value:?} (expected HH:MM or HH:MM:SS)"
                ))
            }
        };
        if hour > 23 {
            return Err(format!("hour {hour} is out of range (0-23)"));
        }
        if minute > 59 {
            return Err(format!("minute {minute} is out of range (0-59)"));
        }
        if second > 59 {
            return Err(format!("second {second} is out of range (0-59)"));
        }
        Ok(Self {
            seconds: hour * 3600 + minute * 60 + second,
        })
    }
}

/// One of the two LED ramps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RampSide {
    Left,
    Right,
}

impl RampSide {
    /// Characteristic carrying the intensity for this ramp.
    #[must_use]
    pub const fn level_uuid(self) -> Uuid {
        match self {
            Self::Left => LED_LEFT_UUID,
            Self::Right => LED_RIGHT_UUID,
        }
    }

    /// Characteristic carrying the schedule start for this ramp.
    #[must_use]
    pub const fn schedule_start_uuid(self) -> Uuid {
        match self {
            Self::Left => SCHEDULE_LEFT_START_UUID,
            Self::Right => SCHEDULE_RIGHT_START_UUID,
        }
    }

    /// Characteristic carrying the schedule end for this ramp.
    #[must_use]
    pub const fn schedule_end_uuid(self) -> Uuid {
        match self {
            Self::Left => SCHEDULE_LEFT_END_UUID,
            Self::Right => SCHEDULE_RIGHT_END_UUID,
        }
    }
}

impl fmt::Display for RampSide {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Left => f.write_str("left"),
            Self::Right => f.write_str("right"),
        }
    }
}

impl FromStr for RampSide {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "left" | "l" => Ok(Self::Left),
            "right" | "r" => Ok(Self::Right),
            _ => Err(format!(
                "invalid ramp side {value:?} (expected left or right)"
            )),
        }
    }
}

/// Schedule window for one ramp.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RampSchedule {
    pub start: DayTime,
    pub end: DayTime,
}

/// Decoded device status (known fields; unknown fields kept as raw bytes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceStatus {
    pub clock: Option<DayTime>,
    pub left_level: Option<u8>,
    pub right_level: Option<u8>,
    pub left_schedule: Option<RampSchedule>,
    pub right_schedule: Option<RampSchedule>,
    pub unknown_f3: Option<Vec<u8>>,
    pub unknown_f4: Option<Vec<u8>>,
    pub unknown_ffb: Option<Vec<u8>>,
    pub unknown_ffc: Option<Vec<u8>>,
}

/// Render bytes as lowercase hex pairs separated by spaces.
#[must_use]
pub fn to_hex(value: &[u8]) -> String {
    value
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Parse a hex string (spaces/colons/dashes/`0x` tolerated) into bytes.
pub fn parse_hex(value: &str) -> Result<Vec<u8>, String> {
    let cleaned = value.trim().trim_start_matches("0x");
    let cleaned: String = cleaned
        .chars()
        .filter(|character| !matches!(character, ' ' | ':' | ',' | '-'))
        .collect();
    if cleaned.is_empty() || cleaned.len() % 2 != 0 {
        return Err(format!("invalid hex payload {value:?}"));
    }
    (0..cleaned.len())
        .step_by(2)
        .map(|index| {
            u8::from_str_radix(&cleaned[index..index + 2], 16)
                .map_err(|_| format!("invalid hex payload {value:?}"))
        })
        .collect()
}
