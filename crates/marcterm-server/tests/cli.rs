use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

struct RunningServer(Child);

impl Drop for RunningServer {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn check_listener(listen: &str, override_listener: bool, nagle: bool, custom_plugins: bool) {
    let directory = tempfile::tempdir().unwrap();
    let state_directory = directory.path().join("state");
    let config_path = directory.path().join("marcterm-server.toml");
    let configured_listener = if override_listener {
        "192.0.2.1:1"
    } else {
        listen
    };
    std::fs::write(
        &config_path,
        format!("listen = '{configured_listener}'\ndata_dir = 'unused-server-state'\n"),
    )
    .unwrap();
    let plugins_directory = directory.path().join("plugins");
    if custom_plugins {
        std::fs::create_dir(&plugins_directory).unwrap();
        std::fs::write(
            plugins_directory.join("init.lua"),
            "return { plugins = { { id = 'example', entry = 'main.lua' } } }",
        )
        .unwrap();
        std::fs::write(
            plugins_directory.join("main.lua"),
            "marcterm.on('server.ready', function() marcterm.storage:set('loaded', true) end)",
        )
        .unwrap();
        std::fs::write(
            &config_path,
            format!("listen = '{configured_listener}'\nplugins_dir = 'missing-plugins'\n"),
        )
        .unwrap();
    }
    let mut command = Command::new(env!("CARGO_BIN_EXE_marcterm-server"));
    command
        .arg("--config")
        .arg(&config_path)
        .arg("--data-dir")
        .arg(&state_directory)
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    if override_listener {
        command.args(["--listen", listen]);
    }
    if nagle {
        command.arg("--nagle");
    }
    if custom_plugins {
        command.arg("--plugins-dir").arg(&plugins_directory);
    }
    let mut server = RunningServer(command.spawn().unwrap());
    let stdout = server.0.stdout.take().unwrap();
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            if let Some(address) = line.strip_prefix("marcterm server listening on http://") {
                let _ = sender.send(address.to_owned());
                break;
            }
        }
    });
    let address: std::net::SocketAddr = receiver
        .recv_timeout(Duration::from_secs(10))
        .unwrap()
        .parse()
        .unwrap();
    let mut stream = TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, address.port())).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    stream
        .write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    assert!(response.starts_with("HTTP/1.1 200"));
    assert!(response.contains("\"status\":\"ok\""));
    let second = Command::new(env!("CARGO_BIN_EXE_marcterm-server"))
        .arg("--config")
        .arg(&config_path)
        .arg("--data-dir")
        .arg(&state_directory)
        .output()
        .unwrap();
    assert!(!second.status.success());
    assert!(String::from_utf8_lossy(&second.stderr).contains("already using this data directory"));
    assert!(!state_directory.join("password.hash").exists());
    if custom_plugins {
        let storage: serde_json::Value = serde_json::from_slice(
            &std::fs::read(state_directory.join("plugins/example/storage.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(storage["values"]["loaded"], true);
    }
}

#[cfg(unix)]
#[test]
fn server_cli_identifies_unusable_data_directory() {
    use std::os::unix::fs::symlink;

    let directory = tempfile::tempdir().unwrap();
    let config = directory.path().join("server.toml");
    std::fs::write(&config, "").unwrap();
    let link = directory.path().join("build-cache");
    symlink(directory.path().join("removed-cache"), &link).unwrap();
    let data = link.join("plugin-dev");
    let result = Command::new(env!("CARGO_BIN_EXE_marcterm-server"))
        .arg("--config")
        .arg(config)
        .arg("--data-dir")
        .arg(&data)
        .output()
        .unwrap();
    assert!(!result.status.success());
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(error.contains("Cannot create server data directory"));
    assert!(error.contains(&data.display().to_string()));
}

#[test]
fn server_cli_custom_plugin_directory_overrides_configuration() {
    check_listener("127.0.0.1:0", false, false, true);
}

#[test]
fn server_cli_accepts_nagle_flag() {
    check_listener("127.0.0.1:0", true, true, false);
}

#[test]
fn server_cli_accepts_local_and_remote_http_listeners_and_locks_its_state() {
    for listen in ["127.0.0.1:0", "0.0.0.0:0"] {
        check_listener(listen, false, false, false);
        check_listener(listen, true, false, false);
    }
}
