#[cfg(target_os = "android")]
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use keyring_core::{CredentialStore, Entry};
pub use secrecy::{ExposeSecret, SecretString};

const SERVICE: &str = "io.marc.term.api-key";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    EmptyDeviceId,
    EmptySecret,
    UnsupportedPlatform,
    StorageUnavailable,
    StorageFailure,
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::EmptyDeviceId => "Device identity must not be empty",
            Self::EmptySecret => "Secret must not be empty",
            Self::UnsupportedPlatform => {
                "Secure credential storage is not supported on this platform"
            }
            Self::StorageUnavailable => "Could not open the native credential store",
            Self::StorageFailure => "Native credential storage operation failed",
        })
    }
}

impl std::error::Error for Error {}

#[derive(Clone)]
pub struct Secrets {
    store: Arc<CredentialStore>,
}

impl Secrets {
    #[cfg(any(
        target_os = "android",
        target_os = "linux",
        target_os = "macos",
        target_os = "windows"
    ))]
    pub fn new() -> Result<Self, Error> {
        #[cfg(target_os = "android")]
        let store =
            android_native_keyring_store::Store::new_with_configuration(&HashMap::from([(
                "name", "marcterm",
            )]));
        #[cfg(target_os = "linux")]
        let store = zbus_secret_service_keyring_store::Store::new();
        #[cfg(target_os = "macos")]
        let store = apple_native_keyring_store::keychain::Store::new();
        #[cfg(target_os = "windows")]
        let store = windows_native_keyring_store::Store::new();
        Ok(Self::with_store(
            store.map_err(|_| Error::StorageUnavailable)?,
        ))
    }

    #[cfg(not(any(
        target_os = "android",
        target_os = "linux",
        target_os = "macos",
        target_os = "windows"
    )))]
    pub fn new() -> Result<Self, Error> {
        Err(Error::UnsupportedPlatform)
    }

    pub fn with_store(store: Arc<CredentialStore>) -> Self {
        Self { store }
    }

    pub fn save(&self, device_id: &str, secret: &str) -> Result<(), Error> {
        let entry = self.entry(device_id)?;
        if secret.is_empty() {
            return Err(Error::EmptySecret);
        }
        entry
            .set_password(secret)
            .map_err(|_| Error::StorageFailure)
    }

    pub fn load(&self, device_id: &str) -> Result<Option<SecretString>, Error> {
        match self.entry(device_id)?.get_password() {
            Ok(secret) => Ok(Some(SecretString::from(secret))),
            Err(keyring_core::Error::NoEntry) => Ok(None),
            Err(_) => Err(Error::StorageFailure),
        }
    }

    pub fn delete(&self, device_id: &str) -> Result<(), Error> {
        match self.entry(device_id)?.delete_credential() {
            Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
            Err(_) => Err(Error::StorageFailure),
        }
    }

    fn entry(&self, device_id: &str) -> Result<Entry, Error> {
        if device_id.trim().is_empty() {
            return Err(Error::EmptyDeviceId);
        }
        self.store
            .build(SERVICE, device_id, None)
            .map_err(|_| Error::StorageFailure)
    }
}
