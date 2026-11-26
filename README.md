<p align="center">
  <img src="icon.png" alt="marcterm logo" width="128" />
</p>

<h1 align="center">marcterm 🖥️</h1>

<p align="center">
  Terminal emulator built with <a href="https://github.com/marc2332/freya">Freya</a> and Rust 🦀
</p>

---

> [!NOTE]
> marcterm is designed around my own usage and setup, so it might behave in unexpected ways on other setups.

![marcterm screenshot](screenshot.png)

---

## 📦 Installation

### Debian / Ubuntu (Linux)

Download the `.deb` for your architecture from [GitHub Releases](https://github.com/marc2332/marcterm/releases/latest), then install it:

```sh
sudo apt install ./marcterm_*-1_amd64.deb
```

The package installs the application, desktop launcher and icon. To update, download and install the newer package.

Release packages are built on Ubuntu 24.04 for amd64. Older distributions may require building from source.

### Cargo

Build and install the desktop package from a checkout:

```sh
cargo install --path crates/marcterm-desktop
```

## ✨ Features

- 🗂️ **Tabs** — open and manage multiple terminal sessions
- 🌿 **Git worktrees** — every worktree is listed under its project with live diff stats, mostly designed around how [marcgit](https://github.com/marc2332/git) works
- ➗ **Panel splitting** — split any panel horizontally or vertically
- ↔️ **Resizable panes** — drag to resize split panels
- 📌 **Collapsible sidebar** — toggle between full and compact icon-only sidebar
- 🔡 **Adjustable font size** — change at runtime with a keyboard shortcut

## ⌨️ Keybindings

### Tabs

| Linux / Windows | macOS | Action |
|---|---|---|
| `Ctrl+Shift+T` | `Cmd+T` | New tab |
| `Ctrl+Shift+W` | `Cmd+W` | Close active tab |
| `Ctrl+Tab` | `Ctrl+Tab` | Next tab |
| `Ctrl+Shift+Tab` | `Ctrl+Shift+Tab` | Previous tab |

### Panels

| Linux / Windows | macOS | Action |
|---|---|---|
| `Alt+P` | `Option+P` | Split panel vertically (top/bottom) |
| `Alt++ / Alt+=` | `Option++ / Option+=` | Split panel horizontally (left/right) |
| `Alt+-` | `Option+-` | Close active panel |
| `Alt+←` | `Option+←` | Focus panel to the left |
| `Alt+→` | `Option+→` | Focus panel to the right |
| `Alt+↑` | `Option+↑` | Focus panel above |
| `Alt+↓` | `Option+↓` | Focus panel below |

### General

| Linux / Windows | macOS | Action |
|---|---|---|
| `Alt+B` | `Option+B` | Toggle sidebar (expanded / collapsed) |
| `Ctrl++ / Ctrl+=` | `Cmd++ / Cmd+=` | Increase font size |
| `Ctrl+-` | `Cmd+-` | Decrease font size |
| `Ctrl+Shift+C` | `Cmd+C` | Copy selected text |
| `Ctrl+Shift+V` | `Cmd+V` | Paste from clipboard |

## ⚙️ Configuration

Client and server settings use separate files in the platform config directory (`~/.config` on Linux):

- `marcterm.toml`: client settings.
- `marcterm-server.toml`: server listener, default shell, and data directory.

The client config looks like this:

```toml
# Shell binary to launch.
shell = "bash"

# Font size in logical pixels.
font_size = 14.0

# Font family used by the terminal. Defaults to the bundled Maple Mono NF.
# font_family = "Cascadia Code"
```

Copy the bundled `marcterm.demo.toml` as a starting point:

```sh
cp marcterm.demo.toml ~/.config/marcterm.toml
cp marcterm-server.demo.toml ~/.config/marcterm-server.toml
```

## Worktree ordering

The server sorts worktrees on every load and refresh. The main worktree stays first, followed by PR status, awake before sleeping, changes before clean, newest commit, and branch type. Awake means a terminal exists in that worktree within the current workspace, not recent terminal output.

PR fetching is part of the listing with a 15-second timeout. Failed lookups use cached statuses when available, otherwise unknown status. Groups keep their saved order and their members follow server order. Manual worktree ordering and the sort button are no longer used.

## Worktree archiving

Archiving removes linked worktree directories through marcgit and keeps their branches.
Dirty worktrees require confirmation before discarding changes, including inside submodules.
Enable the project's sidebar filter to search worktrees and local branches without a checkout. Branch-only rows have a plus-branch icon. Click one to recreate its worktree and open a terminal.
Existing worktrees are always listed. Legacy hide-only archive flags are ignored and never trigger automatic deletion.

## 🔨 Building from source

The workspace currently uses the local marcgit library checkout at `../../marcgit/trunk`, relative to this workspace root.

```sh
cargo build --locked --release
cargo check --locked --workspace
```

### Nix development environments

```sh
nix develop
cargo run --package marcterm-desktop
```

Android:

```sh
nix develop .#android
just android-check
just android
```


### Build a Debian package

On Debian or Ubuntu, install `dpkg-dev` and the native build dependencies, then run:

```sh
cargo install cargo-deb --version 3.8.0 --locked
cargo deb --package marcterm-desktop
```

`cargo-deb` builds the release binary and creates a `.deb` in Cargo's `target/debian` directory using the metadata in `crates/marcterm-desktop/Cargo.toml`. The package includes `/usr/share/applications/io.marc.term.desktop` and its icon.

To package an existing native release build into a chosen directory:

```sh
mkdir -p dist
cargo deb --package marcterm-desktop --no-build --output ./dist/
```

Build on the oldest distribution you intend to support so the generated library dependencies remain compatible.

## 📄 License

This project is open source. See [LICENSE](LICENSE) for details.
