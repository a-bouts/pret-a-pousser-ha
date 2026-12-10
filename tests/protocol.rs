use modulo_bridge::protocol::{
    level_byte, parse_hex, parse_level, to_hex, DayTime, RampSchedule, RampSide, CLOCK_UUID,
    LED_CHARACTERISTICS, LED_LEFT_UUID, LED_RIGHT_UUID, LEVEL_MAX, LEVEL_OFF, LEVEL_ON,
    SCHEDULE_LEFT_END_UUID, SCHEDULE_LEFT_START_UUID, SCHEDULE_RIGHT_END_UUID,
    SCHEDULE_RIGHT_START_UUID, SERVICE_UUID, STATUS_CHARACTERISTICS, UNKNOWN_F3_UUID,
    UNKNOWN_F4_UUID, UNKNOWN_FFB_UUID, UNKNOWN_FFC_UUID,
};

#[test]
fn service_and_characteristic_uuids_match_the_device() {
    assert_eq!(
        SERVICE_UUID.to_string(),
        "c9d9bff1-324c-4b79-bbaf-8a473e6540ec"
    );
    assert_eq!(
        CLOCK_UUID.to_string(),
        "c9d9bff2-324c-4b79-bbaf-8a473e6540ec"
    );
    assert_eq!(
        UNKNOWN_F3_UUID.to_string(),
        "c9d9bff3-324c-4b79-bbaf-8a473e6540ec"
    );
    assert_eq!(
        UNKNOWN_F4_UUID.to_string(),
        "c9d9bff4-324c-4b79-bbaf-8a473e6540ec"
    );
    assert_eq!(
        LED_LEFT_UUID.to_string(),
        "c9d9bff5-324c-4b79-bbaf-8a473e6540ec"
    );
    assert_eq!(
        LED_RIGHT_UUID.to_string(),
        "c9d9bff6-324c-4b79-bbaf-8a473e6540ec"
    );
    assert_eq!(
        SCHEDULE_LEFT_START_UUID.to_string(),
        "c9d9bff7-324c-4b79-bbaf-8a473e6540ec"
    );
    assert_eq!(
        SCHEDULE_RIGHT_START_UUID.to_string(),
        "c9d9bff8-324c-4b79-bbaf-8a473e6540ec"
    );
    assert_eq!(
        SCHEDULE_LEFT_END_UUID.to_string(),
        "c9d9bff9-324c-4b79-bbaf-8a473e6540ec"
    );
    assert_eq!(
        SCHEDULE_RIGHT_END_UUID.to_string(),
        "c9d9bffa-324c-4b79-bbaf-8a473e6540ec"
    );
    assert_eq!(
        UNKNOWN_FFB_UUID.to_string(),
        "c9d9bffb-324c-4b79-bbaf-8a473e6540ec"
    );
    assert_eq!(
        UNKNOWN_FFC_UUID.to_string(),
        "c9d9bffc-324c-4b79-bbaf-8a473e6540ec"
    );
    assert_eq!(LED_CHARACTERISTICS, [LED_LEFT_UUID, LED_RIGHT_UUID]);
    assert_eq!(
        STATUS_CHARACTERISTICS,
        [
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
        ]
    );
}

#[test]
fn power_levels_are_one_byte() {
    assert_eq!(level_byte(true), LEVEL_ON);
    assert_eq!(level_byte(false), LEVEL_OFF);
    assert_eq!(LEVEL_ON, 0x64);
    assert_eq!(LEVEL_OFF, 0x00);
}

#[test]
fn parse_level_accepts_percent_range() {
    assert_eq!(parse_level(0).unwrap(), 0);
    assert_eq!(parse_level(50).unwrap(), 50);
    assert_eq!(parse_level(75).unwrap(), 75);
    assert_eq!(parse_level(100).unwrap(), 100);
    assert!(parse_level(101).is_err());
    assert_eq!(LEVEL_MAX, 100);
}

#[test]
fn day_time_round_trips_seconds_and_bytes() {
    let time = DayTime::from_seconds(33_224).unwrap();
    assert_eq!(time.to_string(), "09:13:44");
    assert_eq!(time.to_le_bytes(), [0xc8, 0x81, 0x00, 0x00]);
    assert_eq!(
        DayTime::from_le_bytes(&[0xc8, 0x81, 0x00, 0x00]).unwrap(),
        time
    );

    let midnight = DayTime::from_seconds(0).unwrap();
    assert_eq!(midnight.to_string(), "00:00:00");
    assert_eq!(midnight.to_le_bytes(), [0x00, 0x00, 0x00, 0x00]);

    let last = DayTime::from_seconds(86_399).unwrap();
    assert_eq!(last.to_string(), "23:59:59");
    assert!(DayTime::from_seconds(86_400).is_err());
    assert!(DayTime::from_le_bytes(&[0x00, 0x00, 0x00]).is_err());
}

#[test]
fn day_time_parses_hhmm_and_hhmmss() {
    assert_eq!("09:28".parse::<DayTime>().unwrap().as_seconds(), 34_080);
    assert_eq!("09:28:07".parse::<DayTime>().unwrap().as_seconds(), 34_087);
    assert_eq!("13:00:00".parse::<DayTime>().unwrap().as_seconds(), 46_800);
    assert_eq!(
        "13:15:00".parse::<DayTime>().unwrap().to_le_bytes(),
        [0x54, 0xba, 0x00, 0x00]
    );
    assert!("24:00".parse::<DayTime>().is_err());
    assert!("12:60".parse::<DayTime>().is_err());
    assert!("12:00:60".parse::<DayTime>().is_err());
    assert!("nope".parse::<DayTime>().is_err());
}

#[test]
fn ramp_side_maps_to_expected_characteristics() {
    assert_eq!(RampSide::Left.level_uuid(), LED_LEFT_UUID);
    assert_eq!(RampSide::Right.level_uuid(), LED_RIGHT_UUID);
    assert_eq!(
        RampSide::Left.schedule_start_uuid(),
        SCHEDULE_LEFT_START_UUID
    );
    assert_eq!(RampSide::Left.schedule_end_uuid(), SCHEDULE_LEFT_END_UUID);
    assert_eq!(
        RampSide::Right.schedule_start_uuid(),
        SCHEDULE_RIGHT_START_UUID
    );
    assert_eq!(RampSide::Right.schedule_end_uuid(), SCHEDULE_RIGHT_END_UUID);
    assert_eq!("left".parse::<RampSide>().unwrap(), RampSide::Left);
    assert_eq!("RIGHT".parse::<RampSide>().unwrap(), RampSide::Right);
    assert!("middle".parse::<RampSide>().is_err());
}

#[test]
fn schedule_holds_start_and_end() {
    let schedule = RampSchedule {
        start: "09:39:00".parse().unwrap(),
        end: "23:24:00".parse().unwrap(),
    };
    assert_eq!(schedule.start.as_seconds(), 34_740);
    assert_eq!(schedule.end.as_seconds(), 84_240);
}

#[test]
fn hex_helpers_round_trip() {
    assert_eq!(to_hex(&[0x00, 0x64, 0x4b]), "00 64 4b");
    assert_eq!(
        parse_hex("90 7e 00 00").unwrap(),
        vec![0x90, 0x7e, 0x00, 0x00]
    );
    assert_eq!(parse_hex("0x4b").unwrap(), vec![0x4b]);
    assert_eq!(parse_hex("c3").unwrap(), vec![0xc3]);
    assert!(parse_hex("abc").is_err());
    assert!(parse_hex("").is_err());
}
