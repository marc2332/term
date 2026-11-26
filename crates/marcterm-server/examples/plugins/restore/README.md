# Restore plugin

One plugin restores both GitUI terminals and Pi conversations, sharing a creation hook, lifecycle cleanup, and private storage namespace.

Follow [the shared setup](../README.md), using `restore` as the source directory and `.marcterm-dev/restore` as the isolated data directory:

```sh
cargo run -p marcterm-server -- \
  --plugins-dir ./crates/marcterm-server/examples/plugins/restore \
  --data-dir ./.marcterm-dev/restore
```

Install only the applications you want to use on the server machine. Pi must be available on the server's PATH. GitUI's detected executable path is saved when available. Starting the server loads registrations without automatically launching GitUI or Pi.

## GitUI

In a normal shell panel connected to this server, change to your repository and run:

```sh
gitui
```

No special action, shell wrapper, or HTTP call is required. On Unix platforms with foreground-process inspection support, the server observes the terminal's foreground job every 250 ms and emits generic process-change events. The plugin recognizes GitUI and records its executable and actual working directory, including directories reached with `cd` after the panel was created.

Leave GitUI open when stopping the server. Restarting restores it in the saved repository. Quitting GitUI and returning to the shell clears its record, so it will not reopen after an intentional exit.

Detection has a short polling delay. Wait for the record to appear before testing recovery. GitUI's exact screen, selection, and command-line flags are not restored. Foreground-process observation is not implemented for Windows terminals.

## Pi bridge

Load the included Pi extension in an interactive Marcterm terminal connected to this server:

```sh
pi --extension /absolute/path/to/marcterm/crates/marcterm-server/examples/plugins/restore/marcterm-restore.ts
```

For subsequent resumed processes to load the bridge automatically, install it in the server account's Pi extensions directory:

```sh
mkdir -p ~/.pi/agent/extensions
cp crates/marcterm-server/examples/plugins/restore/marcterm-restore.ts \
  ~/.pi/agent/extensions/marcterm-restore.ts
```

Review extension code before installation. These instructions target `@earendil-works/pi-coding-agent`. Other Pi versions may require adapting event types or imports.

On `session_start`, the bridge reads the active session file path. It retries while the session is not yet saved, and sends it to the same restore plugin using a terminal-scoped credential injected by Marcterm. No general API key is exposed. Successful acknowledgement means the plugin has persisted the record. Outside Marcterm the extension does nothing.

Send a message in Pi so its conversation has a persisted session file. `/new`, `/resume`, fork, and extension reload update the captured locator. An intentional Pi quit clears the record. Reload and session replacement do not clear it. Non-persistent `--no-session` runs are not saved.

A forced kill of Pi inside a still-running shell cannot reliably clear its record because no shutdown callback runs. Correlating Pi reports with generic process observations remains follow-up work. Use a dedicated test conversation, since recovery resumes an existing conversation rather than cloning it.

## Recovery walkthrough

Verify the appropriate records exist under `plugins/restore/storage.json` in the isolated server data directory. Do not publish this file since it contains local session paths.

Stop the server while GitUI or Pi remains open, then restart with the same source and data directories. The server loads its saved layout, and the shared `terminal.creating` hook looks up each panel's command. GitUI opens in its saved repository, while Pi starts with `pi --session <saved-file>`.

Connecting to an existing live terminal does not relaunch it. Closing a panel clears its record. The Pi extension must remain installed for resumed conversations to keep reporting changes.

The plugin ID remains `restore`, so existing storage namespaces are compatible. To preserve an earlier example's state, keep its previous `--data-dir` while changing only `--plugins-dir` to the unified source directory. Separate old data directories are not merged automatically.

Remove the installed Pi extension file if you no longer want reporting.
