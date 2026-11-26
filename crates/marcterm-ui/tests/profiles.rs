use marcterm_ui::DeviceProfile;

#[tokio::test]
async fn profiles_round_trip_and_atomically_replace_existing_documents() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("nested/devices.json");
    assert!(DeviceProfile::load(&path).await.unwrap().is_empty());

    let profile = DeviceProfile {
        id: "server".into(),
        name: "Desktop".into(),
        endpoint: "http://localhost:8090".into(),
    };
    DeviceProfile::save(&path, std::slice::from_ref(&profile))
        .await
        .unwrap();
    assert_eq!(DeviceProfile::load(&path).await.unwrap(), vec![profile]);

    DeviceProfile::save(&path, &[]).await.unwrap();
    assert!(DeviceProfile::load(&path).await.unwrap().is_empty());
    assert_eq!(
        std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
        1
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}

#[tokio::test]
async fn profiles_support_bare_relative_filenames() {
    let file = tempfile::NamedTempFile::new_in(".").unwrap();
    let path = std::path::Path::new(file.path().file_name().unwrap());
    let profile = DeviceProfile {
        id: "relative-profile".into(),
        name: "Relative device".into(),
        endpoint: "https://example.com".into(),
    };
    DeviceProfile::save(path, std::slice::from_ref(&profile))
        .await
        .unwrap();
    assert_eq!(DeviceProfile::load(path).await.unwrap(), vec![profile]);
}

#[tokio::test]
async fn malformed_profiles_and_failed_replacements_report_errors() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("devices.json");
    async_fs::write(&path, b"not json").await.unwrap();
    assert!(
        DeviceProfile::load(&path)
            .await
            .unwrap_err()
            .starts_with("Cannot read saved devices:")
    );

    let destination = directory.path().join("directory");
    async_fs::create_dir(&destination).await.unwrap();
    assert!(DeviceProfile::save(&destination, &[]).await.is_err());
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 2);
}
