# Pi and Cacophony MCP integration contract

This page documents the Tendril-side contract for Pi and Cacophony consumers that want desktop automation through Tendril's external MCP server.

Pi does **not** expose built-in generic MCP client wiring by itself. Per the Pi docs, external integrations should be packaged as a local extension or a Pi package that registers tools on Pi's side. For Tendril, that bridge should launch Tendril as an MCP stdio subprocess and proxy the stable Tendril tools into Pi/Cacophony.

## Supported launch contract

Tendril's public MCP entrypoint is:

```bash
tendril mcp stdio
```

Equivalent release-facing launch forms are also valid as long as they end in the same argv:

```bash
nix run .#tendril -- mcp stdio
/path/to/tendril mcp stdio
```

### Process expectations

- Tendril serves MCP over the child process **stdin/stdout** pair.
- Clients must send newline-delimited JSON-RPC messages: one compact JSON object per line terminated by `\n` (the MCP stdio transport framing — no `Content-Length` headers, no embedded newlines). Blank separator lines are tolerated.
- Tendril writes MCP responses to stdout and keeps stderr available for diagnostics.
- Closing stdin cleanly ends the server; no daemon or background service is required.
- Tendril is stateless between calls apart from optional config defaults in `$TENDRIL_CONFIG_DIR/config.yaml`.

For raw protocol framing details, see the [MCP guide](../mcp.md).

## Pi packaging assumptions

For Pi consumers, the bridge layer belongs in a Pi extension or Pi package:

- local extensions can live under `.pi/extensions/` or `~/.pi/agent/extensions/`, and
- shared integrations can be published as Pi packages and loaded through `packages` in `.pi/settings.json`.

Tendril does not prescribe the Pi-side wrapper implementation, but the wrapper should treat `tendril mcp stdio` as the only launch contract it depends on.

## Runtime environment and session assumptions

Tendril expects to run inside an active local desktop session for the current user.

### Common assumptions

- Tendril must run on the same machine as the desktop session it is inspecting.
- The process should inherit the normal GUI-session environment for the operator account.
- `TENDRIL_CONFIG_DIR` is optional; if unset, Tendril falls back to the standard user config path.
- Target ids are workflow-scoped: call `list`, then pass those ids into later `capture` or `run` calls.

### Linux

- Tendril expects a detected graphical session.
- X11 support depends on session variables such as `DISPLAY` and `XDG_SESSION_TYPE=x11`.
- Wayland support depends on the active compositor/session tools available to the logged-in user.
- If no usable session is detected, Tendril returns a structured capability error instead of hanging.

### macOS

- Tendril must run in the logged-in user's WindowServer session.
- `list` and `capture` depend on **Screen Recording** consent.
- `run` depends on **Accessibility** consent.

### Windows 11

- Tendril expects the normal interactive desktop session for the current user.
- Desktop/session capability failures are reported as structured errors.

## Stable MCP tool contract

The current stable tool names are:

- `list`
- `capture`
- `run`

Those names are semver-relevant.

### Arguments

| Tool | Required arguments | Optional arguments | Notes |
| --- | --- | --- | --- |
| `list` | none | a place | Discovers windows, displays, and cameras. |
| `capture` | exactly one of `window`, `display`, or `camera` | `max_width`, `max_height`, `format`, `compression`, `timeout_ms`, a place | Returns the picture as an MCP image. Uses the same typed request model as CLI capture; camera frames use AVFoundation/V4L2/DirectShow through ffmpeg. |
| `run` | exactly one of `window` or `display`, plus `input_definition` | `restore_focus`, `no_restore_focus`, `no_lock`, `lock_timeout_ms`, `lock_stale_ms`, `lock_path`, `settle_ms`, `no_picture`, `max_width`, `max_height`, `agent`, `doing`, a place | Returns what changed, and the new picture as an MCP image if anything did. `click("Save")` and `fill("Title", "…")` work controls by name; a name that does not match exactly one control is an error that lists them. `input_definition` is the same text/DSL field accepted by CLI `run`, including pointer-local hover actions such as `move(x,y)` / `hover(x,y)`, double-click actions such as `dblclick(x,y)` / `doubleclick(x,y)`, and wheel actions such as `scroll(x,y,dy)`; `agent` and `doing` are shown to the person at the desktop on a red edge round the window. `person_busy` means they are using it and nothing was done; `stopped_by_person` means they took it back. Focus-restoration and lock options mirror CLI `run` and default to restoring previous focus through the host-local execution queue. |

A place is `remote`, `wsl_tunnel` or `android`; see [the MCP guide](../mcp.md).

Representative `tools/call` payloads:

```json
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"list","arguments":{}}}
{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"capture","arguments":{"window":"window-1","max_width":1440}}}
{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"run","arguments":{"window":"window-1","input_definition":"send(\"hello\")","lock_timeout_ms":5000}}}
{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"run","arguments":{"window":"window-1","input_definition":"hover(320,240),wait(250ms)"}}}
{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"run","arguments":{"window":"window-1","input_definition":"dblclick(320,240),wait(250ms)"}}}
{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"run","arguments":{"window":"window-1","input_definition":"scroll(220,420,8),wait(250ms)"}}}
```

## Schema and semver expectations

Tendril treats MCP tool names, input schemas, and structured result envelopes as versioned public interface.

The authoritative schema source for clients is the `tools/list` response emitted by the running server. In the implementation, those schemas are generated from the same typed Rust request models used by the CLI:

- `list` -> `ListCommand`
- `capture` -> `CaptureRequest`
- `run` -> `RunRequest`

Repository tests assert that those schemas stay aligned with the CLI-facing models, so contract drift is caught as a semver-relevant change.

## Result envelopes

`tools/call` returns `structuredContent` that matches Tendril's CLI `--json` envelope:

- success responses use `{"status":"success","meta":{"command":"..."},"data":...}`
- error responses use `{"status":"error","meta":{"command":"..."},"error":...}`

That means Pi/Cacophony wrappers can share one result parser across CLI JSON and MCP tool execution.

## External-client smoke path

The repository includes a client-oriented smoke probe that launches Tendril as a subprocess, performs:

1. `initialize`
2. `tools/list`
3. `tools/call` for `list`

and verifies that the returned tool metadata and schemas match the published contract.

Manual examples:

```bash
./scripts/mcp-stdio-smoke.sh -- nix run .#tendril -- mcp stdio
./scripts/mcp-stdio-smoke.sh -- /path/to/tendril mcp stdio
```

The automated Rust integration test `crates/tendril/tests/mcp_external_smoke.rs` runs the same smoke path against the built Tendril binary with fixture-backed target data so non-Tendril clients are covered in CI as well.
