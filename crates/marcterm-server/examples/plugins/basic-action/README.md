# Basic action

Follow [the shared setup](../README.md), using this source directory and `.marcterm-dev/basic-action` as the isolated data directory. Requires `curl` and `jq` for these examples.

```sh
curl --fail --silent "$MARCTERM_URL/api/plugins/example/actions/visits" \
  -H "Authorization: Bearer $MARCTERM_TOKEN" \
  -H 'Content-Type: application/json' -d '{"args":{}}'
```

Each successful call returns an incremented `visits` count. Stop and restart the server with the same data directory, sign in again, and repeat. The count survives because it is stored in the `example` plugin's private namespace.

This read/modify/write example is not an atomic counter under concurrent invocation. Storage writes are atomic individually, not transactions spanning multiple calls.
