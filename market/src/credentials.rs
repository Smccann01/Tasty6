use secrecy::SecretString;
use secret_service::{EncryptionType, SecretService};
use serde::Deserialize;
use std::collections::HashMap;

const KEYRING_SERVICE: &str = "io.chainhunter.tastytrade";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TastyEnvironment {
    Production,
    Certification,
}

impl TastyEnvironment {
    #[must_use]
    pub const fn keyring_username(self) -> &'static str {
        match self {
            Self::Production => "prod",
            Self::Certification => "cert",
        }
    }

    #[must_use]
    pub const fn api_base_url(self) -> &'static str {
        match self {
            Self::Production => "https://api.tastyworks.com",
            Self::Certification => "https://api.cert.tastyworks.com",
        }
    }
}

#[derive(Clone, Debug)]
pub struct TastyCredentials {
    pub account_number: SecretString,
    pub client_secret: SecretString,
    pub refresh_token: SecretString,
}

#[derive(Deserialize)]
struct StoredCredentials {
    account_number: String,
    client_secret: String,
    refresh_token: String,
}

impl From<StoredCredentials> for TastyCredentials {
    fn from(mut value: StoredCredentials) -> Self {
        Self {
            account_number: std::mem::take(&mut value.account_number).into(),
            client_secret: std::mem::take(&mut value.client_secret).into(),
            refresh_token: std::mem::take(&mut value.refresh_token).into(),
        }
    }
}

/// Loads the environment-specific tastytrade credential bundle from GNOME Secret Service.
///
/// # Errors
///
/// Returns a sanitized error if the service is unavailable, the item cannot be unlocked,
/// the item is missing, or its JSON contract is invalid.
pub async fn load_tasty_credentials(
    environment: TastyEnvironment,
) -> Result<TastyCredentials, CredentialError> {
    let service = SecretService::connect(EncryptionType::Dh)
        .await
        .map_err(|_| CredentialError::ServiceUnavailable)?;
    let mut attributes = HashMap::new();
    attributes.insert("service", KEYRING_SERVICE);
    attributes.insert("username", environment.keyring_username());
    let mut results = service
        .search_items(attributes)
        .await
        .map_err(|_| CredentialError::LookupFailed)?;

    if results.unlocked.is_empty() && !results.locked.is_empty() {
        let locked = results.locked.iter().collect::<Vec<_>>();
        service
            .unlock_all(&locked)
            .await
            .map_err(|_| CredentialError::UnlockFailed)?;
        results.unlocked.append(&mut results.locked);
    }

    if results.unlocked.len() != 1 {
        return Err(CredentialError::WrongItemCount(results.unlocked.len()));
    }
    let secret = results.unlocked[0]
        .get_secret()
        .await
        .map_err(|_| CredentialError::ReadFailed)?;
    let parsed: StoredCredentials =
        serde_json::from_slice(&secret).map_err(|_| CredentialError::InvalidContract)?;
    validate_stored(&parsed)?;
    Ok(parsed.into())
}

fn validate_stored(value: &StoredCredentials) -> Result<(), CredentialError> {
    if value.account_number.trim().is_empty()
        || value.client_secret.trim().is_empty()
        || value.refresh_token.trim().is_empty()
    {
        return Err(CredentialError::InvalidContract);
    }
    Ok(())
}

#[derive(Debug, thiserror::Error)]
pub enum CredentialError {
    #[error("GNOME Secret Service is unavailable")]
    ServiceUnavailable,
    #[error("credential lookup failed")]
    LookupFailed,
    #[error("credential item could not be unlocked")]
    UnlockFailed,
    #[error("expected exactly one credential item, found {0}")]
    WrongItemCount(usize),
    #[error("credential item could not be read")]
    ReadFailed,
    #[error("credential item does not match the required field contract")]
    InvalidContract,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credential_debug_output_is_redacted() {
        let credentials = TastyCredentials {
            account_number: "account-value".into(),
            client_secret: "client-value".into(),
            refresh_token: "refresh-value".into(),
        };
        let output = format!("{credentials:?}");
        assert!(!output.contains("account-value"));
        assert!(!output.contains("client-value"));
        assert!(!output.contains("refresh-value"));
        assert!(output.contains("REDACTED"));
    }

    #[test]
    fn environment_contract_is_explicit() {
        assert_eq!(TastyEnvironment::Production.keyring_username(), "prod");
        assert_eq!(TastyEnvironment::Certification.keyring_username(), "cert");
        assert_ne!(
            TastyEnvironment::Production.api_base_url(),
            TastyEnvironment::Certification.api_base_url()
        );
    }
}
