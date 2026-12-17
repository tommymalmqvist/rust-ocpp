/// Validate implementation using official json schemas
/// provided by the Open Charge Alliance
#[cfg(test)]
mod schema_validation;

#[cfg(feature = "v2_0_1")]
mod v2_0_1_serde;
