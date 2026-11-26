# Plugin examples

- [Basic action](basic-action/README.md): persistent key-value storage.
- [Restore](restore/README.md): one plugin for GitUI and Pi, including the Pi bridge.

Run these commands from the repository root. Each example is an independent plugin source directory. Use a separate data directory so development cannot change production workspaces or plugin records. `.marcterm-dev` is gitignored and independent of disposable build caches, unlike `target`.

```sh
cargo run -p marcterm-server -- \
  --plugins-dir ./crates/marcterm-server/examples/plugins/basic-action \
  --data-dir ./.marcterm-dev/basic-action
```

Create a key using the same data directory before starting the server:

```sh
cargo run -p marcterm-server -- \
  --data-dir ./.marcterm-dev/basic-action keys create plugin-development
```

The command prints a secret. Keep it private and pass it through an environment variable when signing in. The examples use the normal API authentication flow and the default loopback address.

```sh
export MARCTERM_URL=http://127.0.0.1:8787
read -rs MARCTERM_API_KEY
export MARCTERM_TOKEN=$(
  jq -n --arg api_key "$MARCTERM_API_KEY" '{api_key: $api_key}' |
    curl --fail --silent "$MARCTERM_URL/api/login" \
      -H 'Content-Type: application/json' --data-binary @- |
    jq -r .token
)
unset MARCTERM_API_KEY
```

List registered actions:

```sh
curl --fail --silent "$MARCTERM_URL/api/plugins/actions" \
  -H "Authorization: Bearer $MARCTERM_TOKEN" | jq
```

Restart the server to reload edited Lua files. `--plugins-dir` replaces the default source directory, but does not change storage identity. Records live in `--data-dir/plugins/<plugin-id>/storage.json`. The canonical workspace lives in `--data-dir/workspace/layout.json`.

To reset an example, stop its server first and delete only its dedicated `.marcterm-dev/<example>` directory. This also deletes its API keys and saved workspace. Never point cleanup commands at production state.

Plugins are trusted code running with the server account's privileges. Runtime limits and restricted libraries are not a hostile-code security boundary. Plugin-defined UI and file watching are not included yet. Invoke actions through the authenticated HTTP API.
