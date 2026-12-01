use crate::services::agy_account::keychain;

use super::CloudRelayError;

const SERVICE: &str = "com.ccswitch.desktop.cloudrelay";

pub(crate) trait CredentialStore: Send + Sync {
    fn load(&self, reference: &str) -> Result<Option<String>, CloudRelayError>;
    fn store(&self, reference: &str, value: &str) -> Result<(), CloudRelayError>;
    fn remove(&self, reference: &str) -> Result<(), CloudRelayError>;
}

pub(super) struct SystemCredentialStore;

impl CredentialStore for SystemCredentialStore {
    fn load(&self, reference: &str) -> Result<Option<String>, CloudRelayError> {
        validate_reference(reference)?;
        let value = keychain::read_scoped(SERVICE, reference)
            .map_err(|_| CloudRelayError::CredentialStoreUnavailable)?;
        #[cfg(target_os = "macos")]
        {
            use base64::{engine::general_purpose::STANDARD, Engine as _};
            return value
                .map(|encoded| {
                    let bytes = STANDARD
                        .decode(encoded)
                        .map_err(|_| CloudRelayError::CredentialStoreUnavailable)?;
                    String::from_utf8(bytes)
                        .map_err(|_| CloudRelayError::CredentialStoreUnavailable)
                })
                .transpose();
        }
        #[cfg(not(target_os = "macos"))]
        Ok(value)
    }

    fn store(&self, reference: &str, value: &str) -> Result<(), CloudRelayError> {
        validate_reference(reference)?;
        #[cfg(target_os = "macos")]
        let encoded = {
            use base64::{engine::general_purpose::STANDARD, Engine as _};
            STANDARD.encode(value.as_bytes())
        };
        #[cfg(target_os = "macos")]
        let value = encoded.as_str();
        keychain::write_scoped(SERVICE, reference, value)
            .map_err(|_| CloudRelayError::CredentialStoreUnavailable)
    }

    fn remove(&self, reference: &str) -> Result<(), CloudRelayError> {
        validate_reference(reference)?;
        keychain::remove_scoped(SERVICE, reference)
            .map_err(|_| CloudRelayError::CredentialStoreUnavailable)
    }
}

fn validate_reference(reference: &str) -> Result<(), CloudRelayError> {
    if !reference.is_empty()
        && reference.len() <= 96
        && reference
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        Ok(())
    } else {
        Err(CloudRelayError::CredentialStoreUnavailable)
    }
}
