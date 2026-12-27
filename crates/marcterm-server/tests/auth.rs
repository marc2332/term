use marcterm_server::auth::Auth;
use marcterm_server::keys::ApiKeys;
use marcterm_server::storage::AtomicFile;

#[test]
fn atomic_files_support_bare_relative_filenames() {
    let filename = format!(".marcterm-test-{}", marcterm_server::auth::random_id());
    let path = std::path::Path::new(&filename);
    AtomicFile::save(path, "test contents").unwrap();
    assert_eq!(std::fs::read_to_string(path).unwrap(), "test contents");
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
async fn connected_clients_counts_logins_instead_of_requests() {
    let directory = tempfile::tempdir().unwrap();
    let keys = ApiKeys::new(directory.path().to_path_buf());
    let (key, secret) = keys.create("Test client").unwrap();
    let auth = Auth::new(directory.path().to_path_buf());
    assert_eq!(auth.connected_clients().await, 0);

    let first = auth.login_api_key(&secret).await.unwrap();
    for _ in 0..3 {
        assert!(auth.valid(&first).await);
    }
    assert!(!auth.valid("invalid").await);
    assert_eq!(auth.connected_clients().await, 1);

    let second = auth.login_api_key(&secret).await.unwrap();
    assert_eq!(auth.connected_clients().await, 2);
    auth.logout(&first).await;
    assert_eq!(auth.connected_clients().await, 1);
    assert!(!auth.valid(&first).await);
    assert!(auth.valid(&second).await);

    keys.remove(&key.id).unwrap();
    assert_eq!(auth.connected_clients().await, 0);
    assert!(!auth.valid(&second).await);
}

#[tokio::test]
async fn failed_logins_are_rate_limited() {
    let directory = tempfile::tempdir().unwrap();
    let auth = Auth::new(directory.path().to_path_buf());
    for _ in 0..10 {
        assert_eq!(
            auth.login_api_key("invalid").await.unwrap_err(),
            marcterm_server::auth::LoginError::InvalidKey
        );
    }
    assert_eq!(
        auth.login_api_key("invalid").await.unwrap_err(),
        marcterm_server::auth::LoginError::RateLimited
    );
}

#[tokio::test]
async fn concurrent_validation_observes_revocation_without_a_cache_delay() {
    let directory = tempfile::tempdir().unwrap();
    let keys = ApiKeys::new(directory.path().to_path_buf());
    let (key, secret) = keys.create("Concurrent client").unwrap();
    let auth = Auth::new(directory.path().to_path_buf());
    let token = auth.login_api_key(&secret).await.unwrap();
    let results = futures::future::join_all((0..50).map(|_| auth.valid(&token))).await;
    assert!(results.into_iter().all(|valid| valid));
    keys.remove(&key.id).unwrap();
    let results = futures::future::join_all((0..50).map(|_| auth.valid(&token))).await;
    assert!(results.into_iter().all(|valid| !valid));
}

#[tokio::test]
async fn concurrent_validation_fails_closed_when_the_key_store_is_invalid() {
    let directory = tempfile::tempdir().unwrap();
    let (_, secret) = ApiKeys::new(directory.path().to_path_buf())
        .create("Concurrent client")
        .unwrap();
    let auth = Auth::new(directory.path().to_path_buf());
    let token = auth.login_api_key(&secret).await.unwrap();
    assert!(auth.valid(&token).await);
    std::fs::write(directory.path().join("api-keys.json"), b"invalid").unwrap();
    let results = futures::future::join_all((0..50).map(|_| auth.valid(&token))).await;
    assert!(results.into_iter().all(|valid| !valid));
}

#[tokio::test]
async fn concurrent_logins_and_validation_preserve_sessions() {
    let directory = tempfile::tempdir().unwrap();
    let (_, secret) = ApiKeys::new(directory.path().to_path_buf())
        .create("Test client")
        .unwrap();
    let auth = Auth::new(directory.path().to_path_buf());
    let (first, second) = tokio::join!(auth.login_api_key(&secret), auth.login_api_key(&secret));
    let first = first.unwrap();
    let second = second.unwrap();
    assert_ne!(first, second);
    let (first_valid, second_valid) = tokio::join!(auth.valid(&first), auth.valid(&second));
    assert!(first_valid && second_valid);
    assert_eq!(auth.connected_clients().await, 2);
}
