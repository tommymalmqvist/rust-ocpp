use rust_decimal::Decimal;
use validator::ValidationError;

pub use crate::validation::validate_identifier_string;

/// Validates that a discharge limit is non-positive (less than or equal to zero).
///
/// # Arguments
///
/// * `value` - The Decimal value to validate
///
/// # Returns
///
/// Returns Ok(()) if the value is less than or equal to zero, otherwise returns Err
pub fn validate_discharge_limit(value: &Decimal) -> Result<(), ValidationError> {
    if *value > Decimal::ZERO {
        let mut error = ValidationError::new("discharge_limit_must_be_non_positive");
        error.message = Some("Discharge limit must be less than or equal to zero".into());
        return Err(error);
    }

    Ok(())
}
