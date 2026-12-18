pub mod datetime_rfc3339;

pub(crate) fn deserialize_json_value<'de, D>(
    deserializer: D,
) -> Result<Option<serde_json::Value>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    // Missing fields use the Serde default; an explicit null is still a payload.
    serde::Deserialize::deserialize(deserializer).map(Some)
}
