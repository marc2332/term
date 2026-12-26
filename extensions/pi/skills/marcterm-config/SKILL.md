---
name: marcterm-config
description: Configure and troubleshoot Marcterm clients and servers, bot profiles and Pi skill commands, title and role reporting, and program resume after restart. Use when asked to inspect or change Marcterm configuration, bot storage, or recovery behavior.
---

# Configure Marcterm

## Identify the host first

- Distinguish the desktop-managed local server, a standalone server, and the desktop or Android client. Bot commands, Pi settings, and resume rules apply on the host running the PTY, under its server user. A local file change does not configure a remote host.
- Read [configuration reference](references/configuration.md) for paths, schemas, and examples. Check the installed version or current checkout if they differ. Compare the client's version with `GET /api/identity` on the intended server before diagnosing protocol errors.
- Preserve existing keys and unrelated settings. Do not copy credentials into prompts, commands, docs, or logs. Do not restart a server unless asked. A restart ends live PTYs and can disconnect the terminal running this agent. Explain that before proceeding.

## Configure a bot

- Use the desktop **Bots** editor or the authenticated profile API. The server persists both paths to the same `agent-profiles.json` file. Do not create a second catalog in `marcterm-server.toml`.
- For a profile update, read the current definition and revise only requested fields. Keep its ID. On a revision conflict, reread and reconcile rather than overwriting the newer edit. To back up profiles, copy the catalog privately. Do not replace a running server's catalog by hand.
- Choose an absolute executable path if the launcher is not on the server process's `PATH`. Shell aliases are not executable names. Use host paths for scripts and skills. Test executable resolution without launching a model or starting an extra terminal unless requested.
- For Pi, `--skill /absolute/path/to/SKILL.md` makes a skill available. Append `/skill:name` as a positional prompt only if the bot should invoke it immediately on launch. Use Pi's extension settings for Marcterm tools, not for the bot catalog.
- Changing a profile does not restart its panels. Reopen the **Bots** section or the split chooser if its catalog view is stale. For an agent in a regular terminal, a title or role report changes display metadata, not its profile, permissions, or process.

## Diagnose resume and reporting

- First distinguish a client reconnect from a Linux server restart. Reconnect reattaches to the existing PTY. Restart recovery needs a saved record and a matching current rule. A bot can fall back to a shell when either is missing.
- For a reporting program, confirm the literal program name and arguments the runner reports, its actual foreground executable, and its working directory. For Pi, distinguish a native executable from a Node launcher or shell alias. Check the host's PATH and use `owner_executable` and `program_path` where needed. Keep trust as narrow as practical.
- For a non-reporting program supported by detection, match its foreground executable and arguments exactly and restrict its directories where possible. Do not generate resume records by hand. A config edit does not retroactively restore a conversation from an existing shell fallback.
- For rejected title or role reports, check that the running server understands the updated panel report and that the terminal was created with the reporting socket. Reloading Pi cannot update the server or add missing terminal environment variables.
- Validate configuration and inspect relevant logs without exposing records or secrets. Report separately whether the configuration parsed, the executable resolved, a resume record was captured, and a real restart was verified.
