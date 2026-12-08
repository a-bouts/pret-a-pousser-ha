use modulo_bridge::protocol::{
    level_byte, LED_CHARACTERISTICS, LED_LEFT_UUID, LED_RIGHT_UUID, LEVEL_OFF, LEVEL_ON,
    SERVICE_UUID,
};

#[test]
fn service_and_characteristic_uuids_match_the_device() {
    assert_eq!(
        SERVICE_UUID.to_string(),
        "c9d9bff1-324c-4b79-bbaf-8a473e6540ec"
    );
    assert_eq!(
        LED_LEFT_UUID.to_string(),
        "c9d9bff5-324c-4b79-bbaf-8a473e6540ec"
    );
    assert_eq!(
        LED_RIGHT_UUID.to_string(),
        "c9d9bff6-324c-4b79-bbaf-8a473e6540ec"
    );
    assert_eq!(LED_CHARACTERISTICS, [LED_LEFT_UUID, LED_RIGHT_UUID]);
}

#[test]
fn power_levels_are_one_byte() {
    assert_eq!(level_byte(true), LEVEL_ON);
    assert_eq!(level_byte(false), LEVEL_OFF);
    assert_eq!(LEVEL_ON, 0x64);
    assert_eq!(LEVEL_OFF, 0x00);
}
