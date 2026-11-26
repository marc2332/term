use marcterm_server::config::ServerConfig;

#[test]
fn server_config_loads_only_server_settings() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("marcterm-server.toml");
    std::fs::write(
        &path,
        r#"
listen = "127.0.0.1:9000"
data_dir = "server-state"
shell = "fish"
plugins_dir = "plugins"
"#,
    )
    .unwrap();
    let config = ServerConfig::load(Some(&path)).unwrap();
    config.validate().unwrap();
    assert_eq!(config.listen, "127.0.0.1:9000".parse().unwrap());
    assert_eq!(config.shell.as_deref(), Some("fish"));
    assert_eq!(config.plugins_dir, Some(directory.path().join("plugins")));
    assert_eq!(config.data_dir.unwrap().to_str(), Some("server-state"));

    std::fs::write(&path, "font_size = 16.0").unwrap();
    assert!(ServerConfig::load(Some(&path)).is_err());
    std::fs::write(&path, "shell = [").unwrap();
    assert!(ServerConfig::load(Some(&path)).is_err());
    assert!(ServerConfig::load(Some(&directory.path().join("missing.toml"))).is_err());
}

#[test]
fn server_config_defaults_and_validation() {
    let config: ServerConfig = toml::from_str("").unwrap();
    assert_eq!(config.listen, "127.0.0.1:8787".parse().unwrap());
    assert!(config.shell.is_none());
    config.validate().unwrap();

    for contents in ["shell = ''", "shell = '  '"] {
        let config: ServerConfig = toml::from_str(contents).unwrap();
        assert!(config.validate().is_err());
    }
}
