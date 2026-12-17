use crate::v2_0_1::datatypes::clear_charging_profile_type::ClearChargingProfileType;
use crate::v2_0_1::datatypes::cost_type::CostType;
use crate::v2_0_1::datatypes::evse_type::EVSEType;
use crate::v2_0_1::datatypes::id_token_info_type::IdTokenInfoType;
use crate::v2_0_1::datatypes::relative_time_interval_type::RelativeTimeIntervalType;
use crate::v2_0_1::datatypes::sales_tariff_type::SalesTariffType;
use crate::v2_0_1::enumerations::authorization_status_enum_type::AuthorizationStatusEnumType;
use crate::v2_0_1::enumerations::connector_enum_type::ConnectorEnumType;
use crate::v2_0_1::enumerations::reading_context_enum_type::ReadingContextEnumType;
use crate::v2_0_1::messages::boot_notification::BootNotificationResponse;
use crate::v2_0_1::messages::datatransfer::{DataTransferRequest, DataTransferResponse};
use crate::v2_0_1::messages::set_monitoring_level::SetMonitoringLevelRequest;
use crate::v2_0_1::messages::unlock_connector::UnlockConnectorRequest;
use chrono::Datelike;
use chrono::TimeZone;
use chrono::Utc;
use serde_json::{json, Value};

#[test]
fn evse_and_connector_ids_reject_negative_values() {
    assert!(serde_json::from_value::<UnlockConnectorRequest>(
        json!({"evseId": 0, "connectorId": 1})
    )
    .is_ok());
    for (evse_id, connector_id) in [(-1, 1), (0, -1)] {
        assert!(serde_json::from_value::<UnlockConnectorRequest>(
            json!({"evseId": evse_id, "connectorId": connector_id})
        )
        .is_err());
    }
    assert!(serde_json::from_value::<EVSEType>(json!({"id": -1})).is_err());
    assert!(serde_json::from_value::<IdTokenInfoType>(
        json!({"status": "Accepted", "evseId": [0, -1]})
    )
    .is_err());
}

#[test]
fn charging_profile_stack_level_is_nonnegative() {
    let criteria: ClearChargingProfileType =
        serde_json::from_value(json!({"stackLevel": 0})).unwrap();
    assert_eq!(criteria.stack_level, Some(0));
    assert!(serde_json::from_value::<ClearChargingProfileType>(json!({"stackLevel": -1})).is_err());
}

#[test]
fn cost_amount_multiplier_fits_in_i8() {
    let mut wire = json!({"costKind": "CarbonDioxideEmission", "amount": 1});
    let cost: CostType = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(cost.amount_multiplier, None);

    wire["amountMultiplier"] = json!(-3);
    let cost: CostType = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(cost.amount_multiplier, Some(-3_i8));
    for multiplier in [-129, 128] {
        wire["amountMultiplier"] = json!(multiplier);
        assert!(serde_json::from_value::<CostType>(wire.clone()).is_err());
    }
}

#[test]
fn monitoring_severity_fits_in_u8() {
    let request: SetMonitoringLevelRequest =
        serde_json::from_value(json!({"severity": 9})).unwrap();
    assert_eq!(request.severity, 9);
    for severity in [-1, 256] {
        assert!(
            serde_json::from_value::<SetMonitoringLevelRequest>(json!({"severity": severity}))
                .is_err()
        );
    }
}

#[test]
fn connector_uses_schema_spelling() {
    let wire = r#""sBS1361""#;
    let connector: ConnectorEnumType = serde_json::from_str(wire).unwrap();
    assert_eq!(connector, ConnectorEnumType::SBS1361);
    assert_eq!(serde_json::to_string(&connector).unwrap(), wire);
    assert!(serde_json::from_str::<ConnectorEnumType>(r#""SBS1361""#).is_err());
}

#[test]
fn data_transfer_preserves_payload_and_distinguishes_null_from_missing() {
    for data in [json!({"values": [true, 42]}), Value::Null] {
        let request = json!({"vendorId": "vendor", "data": data});
        let parsed: DataTransferRequest = serde_json::from_value(request.clone()).unwrap();
        assert_eq!(parsed.data, Some(data.clone()));
        assert_eq!(serde_json::to_value(parsed).unwrap(), request);

        let response = json!({"status": "Accepted", "data": data});
        let parsed: DataTransferResponse = serde_json::from_value(response.clone()).unwrap();
        assert_eq!(parsed.data, Some(data));
        assert_eq!(serde_json::to_value(parsed).unwrap(), response);
    }

    let request = json!({"vendorId": "vendor"});
    let parsed: DataTransferRequest = serde_json::from_value(request.clone()).unwrap();
    assert_eq!(parsed.data, None);
    assert_eq!(serde_json::to_value(parsed).unwrap(), request);
}

#[test]
fn tariff_fields_follow_schema_requiredness() {
    let interval = json!({"start": 60});
    let parsed: RelativeTimeIntervalType = serde_json::from_value(interval.clone()).unwrap();
    assert_eq!(parsed.duration, None);
    assert_eq!(serde_json::to_value(parsed).unwrap(), interval);

    let incomplete = json!({"salesTariffEntry": [{"relativeTimeInterval": interval}]});
    assert!(serde_json::from_value::<SalesTariffType>(incomplete).is_err());
}

#[test]
fn reading_context_uses_schema_default() {
    assert_eq!(
        ReadingContextEnumType::default(),
        ReadingContextEnumType::SamplePeriodic
    );
}

#[test]
fn boot_notification_serializes_whole_seconds() {
    let mut wire = json!({
        "currentTime": "2025-01-01T00:00:00.123Z",
        "interval": 60,
        "status": "Accepted"
    });
    let response: BootNotificationResponse = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(response.current_time.timestamp_subsec_millis(), 123);
    wire["currentTime"] = json!("2025-01-01T00:00:00Z");
    assert_eq!(serde_json::to_value(response).unwrap(), wire);
}

#[test]
fn test_id_token_info_serialize_with_none_cache_expiry() {
    let token_info = IdTokenInfoType {
        status: AuthorizationStatusEnumType::Accepted,
        cache_expiry_date_time: None,
        charging_priority: Some(1),
        language1: Some("en".to_string()),
        evse_id: None,
        language2: None,
        group_id_token: None,
        personal_message: None,
    };

    let json = serde_json::to_string_pretty(&token_info).unwrap();
    println!("Serialized with None cache_expiry_date_time:\n{}", json);

    let v: Value = serde_json::from_str(&json).unwrap();

    // Verify cacheExpiryDateTime is NOT in the JSON
    assert!(
        v.get("cacheExpiryDateTime").is_none(),
        "cacheExpiryDateTime should not be in JSON when None"
    );
    assert_eq!(v["status"], "Accepted");
    assert_eq!(v["chargingPriority"], 1);
}

#[test]
fn test_id_token_info_serialize_with_some_cache_expiry() {
    let dt = Utc.with_ymd_and_hms(2025, 12, 31, 23, 59, 59).unwrap();
    let token_info = IdTokenInfoType {
        status: AuthorizationStatusEnumType::Accepted,
        cache_expiry_date_time: Some(dt),
        charging_priority: None,
        language1: None,
        evse_id: None,
        language2: None,
        group_id_token: None,
        personal_message: None,
    };

    let json = serde_json::to_string_pretty(&token_info).unwrap();
    println!("Serialized with Some cache_expiry_date_time:\n{}", json);

    let v: Value = serde_json::from_str(&json).unwrap();

    // Verify cacheExpiryDateTime IS in the JSON
    assert!(
        v.get("cacheExpiryDateTime").is_some(),
        "cacheExpiryDateTime should be in JSON when Some"
    );
    let ts_str = v["cacheExpiryDateTime"].as_str().unwrap();
    println!("Timestamp value: {}", ts_str);
    assert!(ts_str.starts_with("2025-12-31T23:59:59"));
    assert!(ts_str.ends_with('Z'));
}

#[test]
fn test_id_token_info_deserialize_with_none_cache_expiry() {
    let json_str = r#"{
        "status": "Accepted",
        "chargingPriority": 1
    }"#;

    let token_info: IdTokenInfoType = serde_json::from_str(json_str).unwrap();
    println!(
        "Deserialized token_info with missing cacheExpiryDateTime: {:?}",
        token_info
    );

    assert_eq!(token_info.status, AuthorizationStatusEnumType::Accepted);
    assert_eq!(token_info.cache_expiry_date_time, None);
    assert_eq!(token_info.charging_priority, Some(1));
}

#[test]
fn test_id_token_info_deserialize_with_some_cache_expiry() {
    let json_str = r#"{
        "status": "Accepted",
        "cacheExpiryDateTime": "2025-12-31T23:59:59.000Z"
    }"#;

    let token_info: IdTokenInfoType = serde_json::from_str(json_str).unwrap();
    println!(
        "Deserialized token_info with cacheExpiryDateTime: {:?}",
        token_info
    );

    assert_eq!(token_info.status, AuthorizationStatusEnumType::Accepted);
    assert!(token_info.cache_expiry_date_time.is_some());
    let dt = token_info.cache_expiry_date_time.unwrap();
    println!("Parsed datetime: {}", dt);
    assert_eq!(dt.year(), 2025);
    assert_eq!(dt.month(), 12);
    assert_eq!(dt.day(), 31);
}

#[test]
fn test_id_token_info_round_trip_none() {
    let original = IdTokenInfoType {
        status: AuthorizationStatusEnumType::Accepted,
        cache_expiry_date_time: None,
        charging_priority: Some(5),
        language1: Some("de".to_string()),
        evse_id: None,
        language2: None,
        group_id_token: None,
        personal_message: None,
    };

    let json = serde_json::to_string(&original).unwrap();
    let deserialized: IdTokenInfoType = serde_json::from_str(&json).unwrap();

    assert_eq!(original, deserialized);
    println!("Round-trip test (None) passed!");
}

#[test]
fn test_id_token_info_round_trip_some() {
    let dt = Utc.with_ymd_and_hms(2024, 6, 15, 10, 30, 45).unwrap();
    let original = IdTokenInfoType {
        status: AuthorizationStatusEnumType::Accepted,
        cache_expiry_date_time: Some(dt + chrono::Duration::milliseconds(250)),
        charging_priority: Some(3),
        language1: Some("fr".to_string()),
        evse_id: None,
        language2: None,
        group_id_token: None,
        personal_message: None,
    };

    let json = serde_json::to_string(&original).unwrap();
    let deserialized: IdTokenInfoType = serde_json::from_str(&json).unwrap();

    assert_eq!(
        deserialized,
        IdTokenInfoType {
            cache_expiry_date_time: Some(dt),
            ..original
        }
    );
    println!("Round-trip test (Some) passed!");
}
