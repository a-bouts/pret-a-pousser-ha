use uuid::Uuid;

/// GATT service exposed by the Modulo light.
pub const SERVICE_UUID: Uuid = Uuid::from_u128(0xc9d9bff1_324c_4b79_bbaf_8a473e6540ec);
/// First LED ramp characteristic.
pub const LED_LEFT_UUID: Uuid = Uuid::from_u128(0xc9d9bff5_324c_4b79_bbaf_8a473e6540ec);
/// Second LED ramp characteristic.
pub const LED_RIGHT_UUID: Uuid = Uuid::from_u128(0xc9d9bff6_324c_4b79_bbaf_8a473e6540ec);

/// Both LED ramps must be written, in this order.
pub const LED_CHARACTERISTICS: [Uuid; 2] = [LED_LEFT_UUID, LED_RIGHT_UUID];

/// Value written to turn a ramp fully on (100).
pub const LEVEL_ON: u8 = 0x64;
/// Value written to turn a ramp off.
pub const LEVEL_OFF: u8 = 0x00;

/// Byte written to a LED characteristic for the requested power state.
#[must_use]
pub const fn level_byte(on: bool) -> u8 {
    if on {
        LEVEL_ON
    } else {
        LEVEL_OFF
    }
}
