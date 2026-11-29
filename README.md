<p align="center">
  <img src="icon.png" alt="marcterm logo" width="128" />
</p>

# marcterm

marcterm is a terminal emulator for desktop and Android, built in Rust with [Freya](https://github.com/freya-rs/freya). Your terminals keep running on the server even when you close the app, so you can pick up where you left off.

![marcterm desktop showing a project sidebar and split terminal panes](screenshot.png)

## Features

- Start a session on your computer and reopen it on Android.
- On desktop, open tabs, split them into panes, and drag to resize them.
- See your Git worktrees and their changes in the sidebar. Open a terminal right in the worktree you want, with support for [marcgit](https://github.com/marc2332/git).

## Desktop shortcuts

| Action | Linux / Windows | macOS |
| --- | --- | --- |
| New tab | `Ctrl+Shift+T` | `Cmd+T` |
| Close tab | `Ctrl+Shift+W` | `Cmd+W` |
| Next tab | `Ctrl+Tab` | `Ctrl+Tab` |
| Previous tab | `Ctrl+Shift+Tab` | `Ctrl+Shift+Tab` |
| Add a project | `Ctrl+Shift+O` | `Cmd+O` |
| Split into top and bottom panes | `Alt+P` | `Option+P` |
| Split into left and right panes | `Alt+=` | `Option+=` |
| Close the active pane | `Alt+-` | `Option+-` |
| Move focus between panes | `Alt` + arrow keys | `Option` + arrow keys |
| Toggle the sidebar | `Alt+B` | `Option+B` |
| Increase font size | `Ctrl+=` | `Cmd+=` |
| Decrease font size | `Ctrl+-` | `Cmd+-` |
| Copy selected text | `Ctrl+Shift+C` | `Cmd+C` |
| Paste | `Ctrl+Shift+V` | `Cmd+V` |

## Configuration

You don't need a config file to get started. To change the defaults, copy the examples into your config directory (`~/.config` on most Linux setups):

- **App:** Save the [client example](marcterm.demo.toml) as `marcterm.toml`. Set `font_size` or `font_family` to change how your terminal looks. The default is Maple Mono NF at 14 pixels.
- **Server:** Save the [server example](marcterm-server.demo.toml) as `marcterm-server.toml`. Set `listen` to change the address (default `127.0.0.1:8787`), `shell` to choose what opens in a new terminal, or `data_dir` and `plugins_dir` to choose where state and plugins live. The standalone server also accepts `--config PATH`.

To connect to a server you set up, create a key with `marcterm-server keys create NAME`. In the app, choose **Add a device** and enter the server URL and your key.

## Build from source

You'll need a marcgit checkout at `../../marcgit/trunk`, relative to this repository. If you use Nix, run `nix develop` to get the desktop build tools. Then run these commands from the repository root:

```sh
cargo build --locked --release -p marcterm-desktop -p marcterm-server
cargo run --locked -p marcterm-desktop
cargo check --locked --workspace
```

For Android, `just android-check` checks the Rust code and `just android` builds a debug APK:

```sh
nix develop .#android
just android-check
just android
```

## License

[MIT](LICENSE.md).
