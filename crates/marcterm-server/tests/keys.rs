use marcterm_server::auth::Auth;
use marcterm_server::keys::ApiKeys;

#[test]
fn keys_have_sixteen_mixed_case_alphanumeric_characters_and_are_hashed() {
    let directory = tempfile::tempdir().unwrap();
    let keys = ApiKeys::new(directory.path().to_path_buf());
    for index in 0..16 {
        let (info, secret) = keys.create(&format!("Device {index}")).unwrap();
        assert_eq!(secret.len(), 16);
        assert!(secret.bytes().all(|byte| byte.is_ascii_alphanumeric()));
        assert!(secret.bytes().any(|byte| byte.is_ascii_digit()));
        assert!(secret.bytes().any(|byte| byte.is_ascii_uppercase()));
        assert!(secret.bytes().any(|byte| byte.is_ascii_lowercase()));
        let contents = std::fs::read_to_string(directory.path().join("api-keys.json")).unwrap();
        assert!(!contents.contains(&secret));
        assert!(contents.contains(&info.name));
    }
    assert_eq!(keys.list().unwrap().len(), 16);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(directory.path().join("api-keys.json"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[tokio::test]
async fn keys_survive_restart_and_removal_revokes_only_their_sessions() {
    let directory = tempfile::tempdir().unwrap();
    let keys = ApiKeys::new(directory.path().to_path_buf());
    let (first, first_secret) = keys.create("Phone").unwrap();
    let (_, second_secret) = keys.create("Desktop").unwrap();
    let auth = Auth::new(directory.path().to_path_buf());
    let first_token = auth.login_api_key(&first_secret).await.unwrap();
    let second_token = auth.login_api_key(&second_secret).await.unwrap();
    assert_eq!(auth.connected_clients().await, 2);
    keys.remove(&first.id).unwrap();
    assert!(!auth.valid(&first_token).await);
    assert!(auth.valid(&second_token).await);
    assert!(auth.login_api_key(&first_secret).await.is_err());
    assert_eq!(auth.connected_clients().await, 1);

    let restarted = Auth::new(directory.path().to_path_buf());
    assert!(restarted.login_api_key(&second_secret).await.is_ok());
    keys.remove("Desktop").unwrap();
    assert!(restarted.login_api_key(&second_secret).await.is_err());
    assert!(keys.list().unwrap().is_empty());
}

#[tokio::test]
async fn invalid_names_duplicates_and_corrupt_stores_are_rejected() {
    let directory = tempfile::tempdir().unwrap();
    let keys = ApiKeys::new(directory.path().to_path_buf());
    for name in ["", "  ", "Phone\nName", &"a".repeat(129)] {
        assert!(keys.create(name).is_err());
    }
    let (_, secret) = keys.create("Phone").unwrap();
    assert!(keys.create("Phone").is_err());
    assert!(keys.remove("missing").is_err());
    let auth = Auth::new(directory.path().to_path_buf());
    let token = auth.login_api_key(&secret).await.unwrap();
    std::fs::write(directory.path().join("api-keys.json"), "invalid").unwrap();
    assert!(!auth.valid(&token).await);
    assert!(keys.list().is_err());
    assert!(keys.create("Desktop").is_err());
}

#[test]
fn concurrent_key_creation_does_not_lose_entries() {
    let directory = tempfile::tempdir().unwrap();
    std::thread::scope(|scope| {
        for index in 0..8 {
            let path = directory.path();
            scope.spawn(move || {
                ApiKeys::new(path.to_path_buf())
                    .create(&format!("Device {index}"))
                    .unwrap()
            });
        }
    });
    assert_eq!(
        ApiKeys::new(directory.path().to_path_buf())
            .list()
            .unwrap()
            .len(),
        8
    );
}

#[test]
fn cli_creates_lists_and_removes_keys_without_printing_existing_secrets() {
    let directory = tempfile::tempdir().unwrap();
    let config = directory.path().join("server.toml");
    std::fs::write(&config, "").unwrap();
    let run = |arguments: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_marcterm-server"))
            .arg("--config")
            .arg(&config)
            .arg("--data-dir")
            .arg(directory.path())
            .arg("keys")
            .args(arguments)
            .output()
            .unwrap()
    };
    let created = run(&["create", "Phone"]);
    assert!(
        created.status.success(),
        "{}",
        String::from_utf8_lossy(&created.stderr)
    );
    let output = String::from_utf8(created.stdout).unwrap();
    let secret = output
        .lines()
        .find(|line| line.len() == 16 && line.bytes().all(|byte| byte.is_ascii_alphanumeric()))
        .unwrap();
    let listed = run(&["list"]);
    assert!(listed.status.success());
    let listed = String::from_utf8(listed.stdout).unwrap();
    assert!(listed.contains("Phone"));
    assert!(!listed.contains(secret));
    assert!(run(&["remove", "Phone"]).status.success());
    assert!(run(&["list"]).stdout.is_empty());
    assert!(!run(&["remove", "Phone"]).status.success());
}
