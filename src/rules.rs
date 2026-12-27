//! Validation rules several forms share.

use laravel::validation::{Field, RuleError, ValidationRule};

use crate::support::{icons, looks};

/// An icon as an `icon` column holds it: one of the hub's, a brand or a link, but no file.
pub struct EntityIcon;

impl ValidationRule for EntityIcon {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        let icon = field.value.and_then(|value| value.as_str()).unwrap_or_default();

        icons::check(icon, false).map_err(|reason| field.reject(reason))
    }
}

/// One of the colours a person can choose.
pub struct EntityColor;

impl ValidationRule for EntityColor {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        let color = field.value.and_then(|value| value.as_str()).unwrap_or_default();

        match looks::COLORS.contains(&color) {
            true => Ok(()),
            false => Err(field.reject("Pick one of the colours.")),
        }
    }
}
