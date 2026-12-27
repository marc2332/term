use keyring_core::api::CredentialStoreApi;
use keyring_core::{Error as KeyringError, mock};
use marcterm_secrets::{Error, ExposeSecret, Secrets};

#[test]
fn saves_loads_replaces_and_deletes_credentials() {
    let store = mock::Store::new().unwrap();
    let secrets = Secrets::with_store(store.clone());
    assert!(secrets.load("device-one").unwrap().is_none());
    secrets.delete("device-one").unwrap();

    secrets.save("device-one", "test-key-one").unwrap();
    let reopened = Secrets::with_store(store);
    assert_eq!(
        reopened
            .load("device-one")
            .unwrap()
            .unwrap()
            .expose_secret(),
        "test-key-one"
    );
    reopened.save("device-one", "test-key-two").unwrap();
    assert_eq!(
        secrets.load("device-one").unwrap().unwrap().expose_secret(),
        "test-key-two"
    );
    secrets.delete("device-one").unwrap();
    assert!(reopened.load("device-one").unwrap().is_none());
    reopened.delete("device-one").unwrap();
}

#[test]
fn credentials_are_isolated_by_device_and_application() {
    let store = mock::Store::new().unwrap();
    let secrets = Secrets::with_store(store.clone());
    secrets.save("device-one", "test-key-one").unwrap();
    secrets.save("device-two", "test-key-two").unwrap();
    let unrelated = store
        .build("another-application", "device-one", None)
        .unwrap();
    unrelated.set_password("unrelated-test-key").unwrap();

    secrets.delete("device-one").unwrap();
    assert_eq!(
        secrets.load("device-two").unwrap().unwrap().expose_secret(),
        "test-key-two"
    );
    assert_eq!(unrelated.get_password().unwrap(), "unrelated-test-key");
}

#[test]
fn empty_identifiers_and_secrets_are_rejected() {
    let secrets = Secrets::with_store(mock::Store::new().unwrap());
    for device_id in ["", " ", "\n"] {
        assert_eq!(
            secrets.save(device_id, "test-key"),
            Err(Error::EmptyDeviceId)
        );
        assert!(matches!(secrets.load(device_id), Err(Error::EmptyDeviceId)));
        assert_eq!(secrets.delete(device_id), Err(Error::EmptyDeviceId));
    }
    secrets.save("device", "test-key").unwrap();
    assert_eq!(secrets.save("device", ""), Err(Error::EmptySecret));
    assert_eq!(
        secrets.load("device").unwrap().unwrap().expose_secret(),
        "test-key"
    );
}

#[test]
fn storage_errors_are_not_treated_as_missing_credentials() {
    let store = mock::Store::new().unwrap();
    let secrets = Secrets::with_store(store.clone());
    let entry = store.build("io.marc.term.api-key", "device", None).unwrap();
    let credential = entry.as_any().downcast_ref::<mock::Cred>().unwrap();

    credential.set_error(KeyringError::NoStorageAccess(Box::new(
        std::io::Error::other("locked"),
    )));
    assert!(matches!(secrets.load("device"), Err(Error::StorageFailure)));

    credential.set_error(KeyringError::PlatformFailure(Box::new(
        std::io::Error::other("unavailable"),
    )));
    assert_eq!(
        secrets.save("device", "test-key"),
        Err(Error::StorageFailure)
    );

    credential.set_error(KeyringError::PlatformFailure(Box::new(
        std::io::Error::other("unavailable"),
    )));
    assert_eq!(secrets.delete("device"), Err(Error::StorageFailure));
}

#[test]
fn debug_output_and_errors_do_not_expose_secrets() {
    let store = mock::Store::new().unwrap();
    let secrets = Secrets::with_store(store.clone());
    secrets.save("device", "test-key-not-for-display").unwrap();
    let secret = secrets.load("device").unwrap().unwrap();
    assert!(!format!("{secret:?}").contains("test-key-not-for-display"));

    let entry = store.build("io.marc.term.api-key", "device", None).unwrap();
    let credential = entry.as_any().downcast_ref::<mock::Cred>().unwrap();
    credential.set_error(KeyringError::BadEncoding(
        b"test-key-not-for-display".to_vec(),
    ));
    let error = secrets.load("device").unwrap_err();
    assert_eq!(error, Error::StorageFailure);
    assert!(!format!("{error:?} {error}").contains("test-key-not-for-display"));
}
