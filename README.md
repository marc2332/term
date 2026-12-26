<p align="center">
  <img src="icon.png" alt="marcterm logo" width="128" />
</p>

# marcterm

**marcterm** is a terminal emulator for shells and coding agents on desktop and Android, built in Rust with [Freya](https://github.com/freya-rs/freya).

## Features

- **Local and remote terminals:** Run locally on desktop or connect to your server from desktop or Android.
- **Terminal handoff:** View a running terminal on another device and explicitly take control without restarting it.
- **Shared layout:** Each host has one shared layout for its bots, projects, tabs, and panes.
- **Bots:** Launch coding agents from reusable profiles, either in standalone terminals or alongside a shell in a Git worktree. Manage profiles on desktop and open running bots on desktop or Android.
- **Pi integration:** Pi can report its task title, activity, and intentional checkout switches. A valid checkout report moves the live panel in the sidebar without changing Pi's working directory.
- **Split panes:** Split, resize, and swap panes on desktop.
- **Tab groups:** Name and group desktop tabs.
- **Keyboard shortcuts:** Switch tabs, focus panes, or toggle the sidebar.
- **Git worktrees:** Find branches, open terminals in worktrees, and manage them with [marcgit](https://github.com/marc2332/git).
- **Git and PR status:** See diff stats and pull request status in the sidebar.
- **Worktree cleanup:** Archive merged or inactive worktrees, or ones with closed PRs.
- **Android controls:** Tap Esc, Tab, Ctrl+C, and arrow keys. Fit remote terminals to your screen.
- **Program resume:** Opt in to relaunching supported programs after a Linux server restart.
- **Terminal fonts:** Customize font size and family. Maple Mono NF comes bundled.

## Configuration

### Server (`~/.config/marcterm-server.toml`)

```toml
listen = "127.0.0.1:8787"
shell = "bash"
# data_dir = "/path/to/server-state"

# [resume.trust.pi]
# command = ["pi", "--session", "{uuid}"]

# [resume.detect.gitui]
# match = ["gitui"]
# directories = ["~/Projects"]
```

A client reconnects to the same live terminal when only the client disconnects. After a Linux server restart, opt-in resume rules can reopen supported programs. A bot without a usable resume record opens as a labeled shell fallback. The `pi` rule above matches the reported command exactly. If Pi runs under Node and needs explicit paths, set `owner_executable` to the absolute path to Node and `program_path` to the absolute path to Pi in that rule.

### Pi reporting (`~/.pi/agent/settings.json`)

The `extensions` list on the bot host can reference the Marcterm extension in your checkout:

```json
{
  "extensions": ["/path/to/marcterm/extensions/pi/marcterm-worktree.ts"]
}
```

On Unix hosts, the extension makes `/marcterm-title` and `/marcterm-worktree` available inside Marcterm bot panels. Desktop shows a spinner while Pi works and a dot when it stops. The dot does not indicate success.

### Client (`~/.config/marcterm.toml`)

```toml
font_size = 14.0
# font_family = "Cascadia Code"
```

## License

[MIT](LICENSE.md).
