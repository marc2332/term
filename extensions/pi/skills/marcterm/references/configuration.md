# Marcterm configuration reference

## Files and ownership

| File or directory | Purpose |
| --- | --- |
| `~/.config/marcterm.toml` | Client preferences such as `font_size` and `font_family` |
| `~/.config/marcterm-server.toml` | Server settings and resume rules |
| `<server-data>/agent-profiles.json` | Host bot catalog, written atomically by the server |

These are typical Linux paths. Config files respect the platform config directory. The standalone server uses its state directory under `marcterm/server` by default, typically `~/.local/state/marcterm/server`, with a fallback to the local data directory. `--config`, `--listen`, `--shell`, and `--data-dir` select or override standalone settings. The desktop-managed local server uses `marcterm/local-server` under the state or local data directory and reads `shell` and `resume` from the default server config. It binds a loopback port of its own rather than using the standalone `listen` and `data_dir` settings.

## Server and resume examples

```toml
listen = "127.0.0.1:8787"
shell = "bash"
# data_dir = "/absolute/path/to/state"

[resume.trust.pi]
command = ["pi", "--session", "{uuid}"]
# For a Node-based Pi launcher, set both paths for the actual host:
# owner_executable = "/absolute/path/to/node"
# program_path = "/absolute/path/to/pi"

[resume.detect.gitui]
match = ["gitui"]
directories = ["~/Projects"]
```

- Trust rules match a program's own resume report. Match the first argument literally as reported, use `{uuid}` only for a UUID argument, and set `program_path` separately when the reported executable name does not resolve in the server process. `owner_executable` pins the foreground executable that reported the command. Both configured paths must be absolute.
- Trust rules match all arguments by default. `discard_reported_suffix = true` requires an `owner_executable` and allows trailing arguments after the matched prefix. The server discards those arguments rather than replaying them. Do not use it to silently remove flags that restrict access or select a nondefault session directory. Prefer an exact rule for an intentional flag combination.
- Detect rules match a foreground command exactly. Optional `run` overrides the command used during recovery. Both rule types accept `directories` to restrict the working directory. `~` is supported there. An omitted or empty list permits any working directory.
- Rules load at server startup. To validate a standalone TOML file without opening a listening socket, use the matching server binary with `--config <config> --data-dir <scratch-directory> keys list`. This checks parsing and rule syntax, not executable ownership or successful capture. Do not print real keys or change the live data directory during validation.

## File-backed bot catalog

The server stores an array of flattened profile definitions with `id`, `revision`, `name`, `icon`, optional `icon_color`, `executable`, and `args`. IDs are server-generated and stay stable across edits. `revision` protects against stale edits. A missing catalog is an empty catalog. Keep it private and do not put credentials in commands or skill files.

Prefer the desktop editor or the authenticated HTTP API for changes:

| Request | Purpose |
| --- | --- |
| `GET /api/sessions/agents` | List safe summaries. Executable and argument details are not included |
| `GET /api/agent-profiles/{id}` | Read the full definition and current revision |
| `POST /api/agent-profiles` | Create from `name`, `icon`, optional `icon_color`, `executable`, and `args` |
| `PUT /api/agent-profiles/{id}` | Update with the current `revision` and all draft fields |
| `DELETE /api/agent-profiles/{id}?revision=<revision>` | Delete the profile without closing its running panels |

Example **Command** field for a profile that invokes a named skill at startup:

```text
/absolute/path/to/pi --skill /absolute/path/to/skills/bot-reviewer/SKILL.md /skill:bot-reviewer
```

The editor parses quoting into arguments. It does not expand environment variables, interpret pipes, or start a shell. The API takes the executable and argument array separately. Profiles are shared by all authenticated clients of that host, and no server restart is needed to edit one. Use the editor or API to update profiles on a running host.

## Pi reporting

The extension source is `extensions/pi/marcterm-worktree.ts`. Configure its absolute path under `extensions` in the host user's `~/.pi/agent/settings.json`. The extension uses the private per-panel socket in `MARCTERM_CHECKOUT_SOCKET`, not a server API key. It can report titles and roles for regular terminals and profile bots on supported Unix hosts. Both regular terminals and profile bots can report a checkout move, even without a title or role. Reporting a checkout does not change Pi's working directory.

- `/marcterm-title Review the layout` sets only the task title.
- `/marcterm-title --role reviewer Review the layout` sets both title and role.
- `marcterm_set_title` with `{"role":"reviewer"}` leaves the task title unchanged. A role matches a unique profile name on the current host without regard to case. If no profile matches uniquely, Marcterm uses the standard role icon.
