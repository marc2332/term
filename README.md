<p align="center">
  <img src="icon.png" alt="marcterm logo" width="128" />
</p>

# marcterm

marcterm is a terminal emulator for desktop and Android, built in Rust with [Freya](https://github.com/freya-rs/freya).

## Features

- **Local and remote terminals:** Run locally on desktop or connect to your server from desktop or Android.
- **Session handoff:** Pick up a running session on another device.
- **Workspace sync:** Keep projects, tabs, and pane layouts in sync across devices.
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

# [resume.trust.pi_bolt]
# command = ["pi-bolt", "--session", "{uuid}"]
# owner_executable = "/absolute/path/to/the/pi-bolt/native/pi"
# program_path = "/absolute/path/to/the/pi-bolt/launcher"
# discard_reported_suffix = true

# [resume.detect.gitui]
# match = ["gitui"]
# directories = ["~/Projects"]
```

On desktop, use the plus on the **Bots** heading to add a profile. Use the play button inside a profile row to start a standalone run. Choose **Icon color** to tint a generic icon, or **Default** to keep the theme color. Branded icons keep their original colors. Right-click a profile to edit or remove it, or a panel row to close it. Each device opens directly to one shared layout with its bots, projects, and terminals. The catalog belongs to the connected host. Any authenticated client can manage it. Enter the executable and its arguments in **Command**, for example `pi-bolt --append-system-prompt "Your name is Builder"`. Unquoted line breaks can separate arguments. Marcterm splits the command without running a shell, then launches it as the server user.

To enable reporting for Pi or Pi-Bolt, add the extension to `~/.pi/agent/settings.json` on the host running the bot. Merge this entry into your existing `extensions` list and adjust the path to your checkout:

```json
{
  "extensions": ["~/Projects/marcterm/trunk/extensions/pi/marcterm-worktree.ts"]
}
```

Start a new bot run or use `/reload` in an existing one. The extension only registers its tools and commands inside Marcterm bot panels.

In Pi, use `/marcterm-worktree /path/to/checkout` after intentionally switching worktrees. The agent can also call `marcterm_report_worktree`. Marcterm validates the checkout and moves the same live terminal automatically. The project's repository must already be open on the host. Moving the panel does not change Pi's working directory. This integration is available on Unix hosts.

Install `extensions/pi/skills/marcterm-worktree/` in `~/.pi/agent/skills/` on the bot host to teach Pi when to move the panel and how to identify the right checkout. The extension also lets Pi report a short task title for the sidebar once the task is clear. Use `/marcterm-title Fix split focus` to set it manually. The title follows the panel across moves and reconnects. Untitled panels show the bot's name. On desktop, Pi activity shows a spinner while the agent is working and a dot when it stops. Selecting that bot or returning focus to Marcterm clears the dot. It does not indicate success.

On Android, open a standalone bot from **Bots** or a bot panel under its worktree. Bot panels open as read-only observers until you tap **Take control**. Create and manage bot profiles on desktop.

Bot panels reconnect to the same live terminal when only the client disconnects. After a Linux server restart, the existing `[resume.trust]` and `[resume.detect]` rules apply to bot panels too. Conversation recovery requires a runner that can reopen its saved session. The Pi-Bolt example verifies the native executable and session ID, and skips extra flags in the reported command rather than running them. Run `pi-bolt --resume` in an existing shell fallback to choose a conversation that was not captured before restart. A bot resumed by a rule can still report checkout changes. Without a matching rule and a saved resume record, Marcterm opens a labeled shell fallback rather than silently starting a new bot conversation.

New standalone bot files live under `host-workspace/bot-runs/<panel-id>` in the server data directory and are kept when a panel closes. Update server and clients together for protocol v6. Older saved layouts are not loaded automatically. Back up the server data directory before upgrading a host with saved workspaces.

### Client (`~/.config/marcterm.toml`)

```toml
font_size = 14.0
# font_family = "Cascadia Code"
```

## License

[MIT](LICENSE.md).
