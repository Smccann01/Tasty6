use crate::permissions::{OperatingMode, PermissionSet};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SystemConfig {
    pub schema_version: u16,
    pub mode: OperatingMode,
    pub permissions: PermissionSet,
    pub timestamp_precision: String,
    pub timezone: String,
    pub numeric_policy: String,
    pub settings: BTreeMap<String, Value>,
}

impl SystemConfig {
    #[must_use]
    pub fn baseline(mode: OperatingMode) -> Self {
        Self {
            schema_version: 1,
            mode,
            permissions: PermissionSet::baseline(mode),
            timestamp_precision: "nanoseconds".to_owned(),
            timezone: "UTC".to_owned(),
            numeric_policy: "fixed-point-for-money; f64-only-for-model-output-with-tolerance"
                .to_owned(),
            settings: BTreeMap::new(),
        }
    }

    /// Validates schema, time, mode, and permission invariants.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError`] when any invariant is violated.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.schema_version != 1 {
            return Err(ConfigError::UnsupportedSchema(self.schema_version));
        }
        if self.mode != self.permissions.mode {
            return Err(ConfigError::ModeMismatch);
        }
        if self.timezone != "UTC" {
            return Err(ConfigError::NonUtcTimezone(self.timezone.clone()));
        }
        self.permissions.validate().map_err(ConfigError::Permission)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ConfigHash(pub String);

/// Serializes a value using recursively sorted JSON object keys.
///
/// # Errors
///
/// Returns the underlying serialization error if `value` cannot be represented as JSON.
pub fn canonical_json<T: Serialize>(value: &T) -> Result<Vec<u8>, serde_json::Error> {
    let value = serde_json::to_value(value)?;
    serde_json::to_vec(&sort_value(value))
}

/// Computes the SHA-256 digest of canonical JSON configuration bytes.
///
/// # Errors
///
/// Returns the underlying serialization error if `value` cannot be represented as JSON.
pub fn hash_config<T: Serialize>(value: &T) -> Result<ConfigHash, serde_json::Error> {
    let digest = Sha256::digest(canonical_json(value)?);
    Ok(ConfigHash(hex::encode(digest)))
}

fn sort_value(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let sorted = map
                .into_iter()
                .map(|(key, value)| (key, sort_value(value)))
                .collect();
            Value::Object(sorted)
        }
        Value::Array(values) => Value::Array(values.into_iter().map(sort_value).collect()),
        scalar => scalar,
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("unsupported configuration schema {0}")]
    UnsupportedSchema(u16),
    #[error("configuration mode does not match permission mode")]
    ModeMismatch,
    #[error("canonical timezone must be UTC, got {0}")]
    NonUtcTimezone(String),
    #[error(transparent)]
    Permission(#[from] crate::permissions::PermissionError),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_hash_is_independent_of_map_insertion_order() {
        let mut first = SystemConfig::baseline(OperatingMode::Replay);
        first.settings.insert("z".to_owned(), Value::from(1));
        first.settings.insert("a".to_owned(), Value::from(2));

        let mut second = SystemConfig::baseline(OperatingMode::Replay);
        second.settings.insert("a".to_owned(), Value::from(2));
        second.settings.insert("z".to_owned(), Value::from(1));
        assert_eq!(hash_config(&first).unwrap(), hash_config(&second).unwrap());
    }
}
