<p align="center">
  <img src="icon.png" alt="marcterm logo" width="128" />
</p>

# marcterm

**marcterm** is a terminal emulator for shells and coding agents on desktop and Android, built in Rust with [Freya](https://github.com/freya-rs/freya).

## Features

- **Local and remote terminals:** Run locally on desktop or connect to your server from desktop or Android.
- **Terminal handoff:** View a running terminal on another device and explicitly take control without restarting it.
- **Shared layout:** Each host has one shared layout for its bots, projects, tabs, and panes.
- **Bots:** Launch coding agents from reusable profiles, in standalone terminals on desktop. Open running bots on desktop or Android.
- **Pi integration:** Pi can open interactive programs in splits, list, focus and close panels in its tab, and report its task title, activity and intentional checkout switches. A valid checkout report moves the live panel in the sidebar without changing Pi's working directory.
- **Split panes:** Split directly into a new terminal, and resize or swap panes on desktop.
- **Tab groups:** Name and group desktop tabs.
- **Keyboard shortcuts:** Switch tabs, focus panes, or toggle the sidebar.
- **Git worktrees:** Find branches, open terminals in worktrees, and manage them with [marcgit](https://github.com/marc2332/git).
- **Git and PR status:** See diff stats and pull request status in the sidebar.
- **Worktree cleanup:** Archive merged or inactive worktrees, or ones with closed PRs.
- **Android controls:** Tap Esc, Tab, Ctrl+C, and arrow keys. Fit remote terminals to your screen.
- **Program resume:** Opt in to relaunching supported programs after a Linux server restart.
- **Terminal fonts:** Customize font size and family. Maple Mono NF comes bundled.
- **Inline images:** Display Sixel, iTerm2 OSC 1337 `File`, and direct Kitty graphics in terminal panes. Try `kitten icat --transfer-mode=stream image.png`.

## Configuration

The [marcterm skill](extensions/pi/skills/marcterm/SKILL.md) covers panels, worktrees, bot profiles, configuration and recovery. Install it with:

```sh
npx skills add marc2332/term --skill marcterm --global
```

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

### Pi integration (`~/.pi/agent/settings.json`)

The `extensions` list on the bot host can reference the Marcterm extension in your checkout:

```json
{
  "extensions": ["/path/to/marcterm/extensions/pi/marcterm-worktree.ts"]
}
```

The skill provides instructions. The extension provides the tools. With an updated Unix host and client, ask Pi to **open gitui** to launch `gitui` in a new panel on the right, or **open gitui below** for a lower split. To **open htop below GitUI**, Pi passes GitUI's `panel_id` from `marcterm_list_panels` as `target_panel_id` to `marcterm_split`. Omitting the target splits the calling panel. Executables run on the PTY host with literal arguments. The default directory is Pi's current directory. Standalone profile bots remain single-panel until moved into a worktree.

Programs with the panel socket can launch commands as the server user and list, request focus for or terminate sibling panels in the same tab. Closing a panel affects all attached clients. Focus requests only apply to clients displaying that tab.

On Unix hosts, Pi can report a title in bot panels or regular terminals. For example, `/marcterm-title --role reviewer Review the sidebar` sets the title and role icon together. Omit `--role` to keep the current role, or use `--role none` to clear it. A role uses the icon and color of a uniquely matching bot profile on the current host, matched by name without regard to case. Otherwise it uses the standard role icon. A skill can call `marcterm_set_title` with a role and no title to update the role without replacing the current task title. A regular terminal that reports a title appears as an agent in its existing section and does not become a saved bot profile. Both regular terminals and profile bots can move using `/marcterm-worktree`, even before reporting a title or role. Desktop shows a spinner while Pi works and a dot when it stops. The dot does not indicate success. A normal Pi exit clears the detected identity from a regular terminal without closing it. Reloading Pi leaves the identity in place.

### Client (`~/.config/marcterm.toml`)

```toml
font_size = 14.0
# font_family = "Cascadia Code"
```

## License

[MIT](LICENSE.md).
