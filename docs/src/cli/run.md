# `tendril run`

Use `tendril run` to send text or explicit input sequences to a selected target.

## Example

```bash
tendril --window <id> run 'send("hello")'
tendril --window <id> run 'hold(ctrl),c,release(ctrl),wait(250ms),send("done")'
tendril --window <id> run 'hover(320,240),wait(250ms)'
tendril --window <id> run 'dblclick(320,240),wait(250ms)'
tendril --window <id> run 'scroll(220,420,8),wait(250ms)'
tendril --window <id> run --no-restore-focus 'send("leave focus here")'
```

## What a run tells you

`run` takes a picture, acts, waits until the screen stops changing, and compares the two. Its first line says what happened:

```text
3 areas changed.
Nothing changed.
1 area changed. Opened window 0x1c00007 "Save as".
The window closed.
2 areas changed. Still changing after 2600 ms.
```

```bash
tendril --window <id> run -o after.png 'lclick(60,231)'   # the new picture, a red box round each change
tendril --window <id> run --settle-ms 8000 'Return,wait(1ms)'  # a slow page: wait longer
tendril --window <id> run --no-picture 'send("hello")'    # act without looking
```

With `--json`, `data.screen` has the same line as `summary`, `changed`, `settled`, the `changes` as boxes in the coordinates `run` takes, and the windows that `opened` or `closed`. Over MCP the picture comes back as an image when something changed.

The screen has settled when it has not changed for 0.6 seconds. A blinking text cursor does not count as a change. The execution lock is held until the last picture is taken. If the screen cannot be read, the run still succeeds and the line says why there is no picture.

## The person at the desktop goes first

A run starts when they have touched no key and no mouse for three seconds. While it acts, a red edge round the window says who is acting and what they are doing. Any key, click, scroll or movement of theirs stops it at once.

```bash
tendril --window <id> run --agent Birch --doing 'filling in the trail log' 'fill("Trail", "Ridge loop")'
```

When it had to wait, the answer says how long in `waited_for_person_ms`.

The edge then reads "Birch is filling in the trail log. Any key or the mouse stops it." Without `--agent` it takes the name from `$TENDRIL_AGENT`, which `--remote` takes along, or says "An agent". Without `--doing` it says what kind of input is going on. It never shows what is typed, clicks go through it, and it is not in Tendril's lists, pictures or changes.

Two errors come from this, and neither is a fault:

| Code | Meaning | What to do |
| --- | --- | --- |
| `person_busy` | They did not pause in 30 seconds. Nothing was done. | Do something else and try later, or ask them for a turn. Tendril never takes one by itself. |
| `stopped_by_person` | They touched something during the run. `details.actions_done` says how many actions were finished; the next may be half done. | Look again before going on. |

No modifier key stays down after a stop, focus goes back to where they were, and the pointer stays where they put it.

This works on macOS and on Linux with X11. On Wayland, Windows and Android a run does not wait, shows no edge and cannot be stopped this way. The times and the edge are in the [configuration](../reference/configuration.md#person); `pause_ms: 0` turns waiting and stopping off, for a desktop nobody sits at.

## Controls by name

```bash
tendril --window <id> run 'fill("Title", "Ridge loop"), click("Save")'
tendril --window <id> run 'click("Save", button)'   # the button, not a link or a menu item
tendril --window <id> run 'click(@k7q2xd)'          # the id from list-elements
```

Commas or new lines separate actions. Two actions with nothing between them are refused, not typed.

`click` (or `press`, or `element`) clicks the middle of the control. `fill` clicks a field, selects what is in it and types over it; an empty text clears it. Capitals and a closing colon or ellipsis in a name make no difference. A button is preferred to a label with the same name.

Each name is looked up on a fresh list just before its action. A control that is not there yet gets up to two seconds to appear, if an earlier action in the run may bring it. When two controls match, or none does, the run stops:

```text
2 controls are called "Save". Nothing was done. Found:
  button "Save" @9rxrp9 at 318,293
  button "Save" @nw5x2p at 58,231
```

The codes are `control_ambiguous`, `control_not_found`, and `control_changed` for an id whose control has gone or is no longer what it was. `details.found` has the same list and `details.actions_done` how many actions ran before it. See the [accessibility contract](../reference/accessibility.md).

`fill` and ids like these work on macOS and Linux. Windows has names and its own ids. Android has its own verbs, such as `tap_text("Save")`.

## Input forms

The current shared command model supports three payload shapes:

- plain text,
- DSL sequences, and
- normalized action lists.

The CLI accepts an `input_definition` argument and validates it into the shared typed run model used by the CLI and MCP tool surface.

### Text vs DSL ambiguity guard

A single argument without DSL metacharacters is normally treated as plain text. To avoid accidentally typing command-looking input into the focused window, Tendril rejects single bare segments that look like DSL mistakes instead of silently demoting them to text.

Examples that now fail with `invalid_run_input` and a structured `hint`:

```bash
tendril --window <id> run 'Return'
tendril --window <id> run 'type "hi"'
```

Use explicit DSL syntax for automation text, such as `send("hi")` or `send("hi"),Return`. Genuine text remains valid, for example `tendril --window <id> run 'hello world'` still types `hello world`.

### Unicode text on Linux/X11

Linux/X11 key synthesis is limited by the active keyboard map: XTEST can only press keycodes that the X server maps to the requested character. ASCII text continues to use direct key events. When `send("...")` encounters text such as `Café π — emoji ✓ quoted text` that is not present in the keyboard map, Tendril falls back to a transient X11 selection owner and asks the focused application to paste the UTF-8 text.

For ordinary editable controls, Tendril temporarily owns `CLIPBOARD` and dispatches Ctrl+V. For XTerm-like terminal targets, Ctrl+V is not a paste shortcut, so Tendril tries terminal-compatible paste semantics first: `PRIMARY` + Shift+Insert, then `CLIPBOARD` + Shift+Insert, then `CLIPBOARD` + Ctrl+Shift+V before falling back to Ctrl+V. This lets agents send Unicode shell commands such as `printf '%s\n' 'Terminal 😀 Café π — ✓'` into X11 terminals.

The fallback is intentionally short-lived and visible in JSON `notes`: Tendril owns the selected X11 selection only for the paste serve window, serves the UTF-8 text to the requesting application, and releases ownership before `run` returns. If no application requests the selection data, `run` fails with `clipboard_paste_unserved` instead of silently claiming success. Release explicit held modifiers before a Unicode `send(...)`; the fallback does not run while a DSL `hold(...)` modifier is still active.

### Browser navigation guard on Linux/X11

On Linux/X11, Tendril can focus the browser's top-level window, but the browser still decides how synthetic XTEST key chords interact with its current internal focus. Firefox can keep focus inside an existing page input, so a sequence like this may report successful dispatch while typing the URL into the page instead of navigating:

```bash
# Rejected for X11 browser window targets when the text looks like a URL.
tendril --window <browser-id> run \
  'hold(ctrl),l,release(ctrl),send("file:///tmp/task.html"),Return'
```

Tendril rejects that known-unsafe browser-navigation shape with `invalid_run_input` and a remediation hint instead of silently typing URL text into the page. Use a capture-act-verify pattern that targets the visible browser chrome:

1. Capture the browser and identify the address bar coordinates in source-space.
2. Click the visible address bar.
3. Select existing address text, type the URL, and press Return.
4. Recapture and verify the page/title changed before sending page clicks.

```bash
tendril --window <browser-id> capture -o browser-before.png
# Convert capture-space to source-space if the capture was scaled.
tendril --window <browser-id> run \
  'lclick(<address_bar_x>,<address_bar_y>),hold(ctrl),a,release(ctrl),send("file:///tmp/task.html"),Return,wait(1000ms)'
tendril --window <browser-id> capture -o browser-after.png
```

This keeps normal text input and page shortcuts available while preventing the specific Ctrl+L URL-send failure mode observed on X11 Firefox.

## Supported action families

The current model covers:

- key taps,
- modifier hold and release,
- `send("...")`,
- timed waits,
- left/right/middle clicks,
- pointer-only moves/hover with `move(x,y)` or `hover(x,y)`,
- left-button double-clicks,
- drag gestures, and
- wheel scrolls with `scroll(x,y,dy)`.

`move(x,y)` and the alias `hover(x,y)` move the pointer to source-space coordinates `x,y` without pressing a mouse button. Use this for menu hover states, tooltips, map/canvas overlays, autohide UI, and other capture-act-verify workflows where a click would mutate state. Malformed pointer-move actions (wrong argument count or non-numeric coordinates) fail with structured `invalid_run_input` diagnostics naming the parse stage, action index, and offending action. The shared typed action-list model represents the same gesture as `{ "type": "pointer_move", "x": <number>, "y": <number> }`. It works on Linux/X11 and macOS. Linux/X11 delivery uses XTEST motion events and preserves the normal focus transfer, focus restoration, pointer restoration, and execution-lock behavior used by other `run` actions; pass `--no-restore-focus` when a workflow intentionally needs the pointer to remain hovering for a later manual step or capture.

`dblclick(x,y)` and the alias `doubleclick(x,y)` move the pointer to source-space coordinates `x,y` and dispatch a calibrated primary-button double-click. Malformed double-click actions (wrong argument count or non-numeric coordinates) fail with structured `invalid_run_input` diagnostics naming the parse stage, action index, and offending action. The shared typed action-list model represents the same gesture as `{ "type": "double_click", "x": <number>, "y": <number> }`. Linux/X11 delivery uses XTEST and preserves the normal focus transfer, focus restoration, pointer restoration, and execution-lock behavior used by other `run` actions. macOS delivery posts two CoreGraphics mouse down/up pairs at the target point with the `kCGMouseEventClickState` field set to `1` then `2`, so the application registers a single double-click rather than two independent clicks.

`scroll(x,y,dy)` moves the pointer to source-space coordinates `x,y` and sends native wheel ticks under that pointer. Positive `dy` scrolls down, negative `dy` scrolls up, and `dy=0` is rejected as `invalid_run_input`. Linux/X11 delivery uses XTEST wheel buttons and currently accepts up to 120 ticks in one action to prevent accidental unbounded event loops. macOS delivery warps the cursor to the target point and posts a native CoreGraphics scroll-wheel event (`CGEventCreateScrollWheelEvent`) in line units with its location pinned to `x,y`; the model's positive-down / negative-up convention is preserved by negating the delta for CoreGraphics' opposite sign.

## Focus restoration

`tendril run` restores prior user focus by default when the active adapter can observe and restore it. This keeps short automation bursts from leaving the operator's desktop focused on the agent-targeted window.

- Use the default `--restore-focus` behavior for quick agent actions on a shared desktop.
- Use `--no-restore-focus` when a workflow intentionally wants focus to remain on the target, for example before a longer manual/operator handoff.
- On Linux X11 and macOS, Tendril records the active window and the pointer before it acts, then restores both. On macOS a menu that the run opened stays open, and focus stays with it.
- On generic Wayland and Windows sessions where Tendril cannot yet perform a reliable restore in this adapter path, the command still succeeds but reports `focus_restored: false` and a clear `restore_error`/note explaining the limitation.

Agents should still follow the capture-act-verify loop and avoid racing the operator. If a run reports restoration failure, pause and recapture before sending more input.

## Host-local execution lock

`tendril run` uses a host-local execution lock/queue by default so concurrent agents do not interleave keystrokes, clicks, focus changes, or waits on the same desktop session.

Useful controls:

```bash
# default: wait in the local queue
tendril --window <id> run 'send("hello")'

# opt out only if another layer already serializes desktop control
tendril --window <id> run --no-lock 'send("hello")'

# bound queue waiting
tendril --window <id> run --lock-timeout-ms 5000 'send("hello")'

# isolate a test/sandbox lock root
tendril --window <id> run --lock-path /tmp/my-tendril-lock 'send("hello")'
```

See [Execution lock and queue](../reference/execution-lock.md) for JSON metadata, stale-lock behavior, config, and environment controls.

## Result details

Structured output reports:

- the selected target,
- whether focus was required,
- whether focus was transferred,
- the number of executed actions,
- `previous_focus` when a pre-run focus snapshot was captured,
- whether focus was restored,
- whether the pointer was restored,
- `restore_error` when restoration was requested but unavailable or failed,
- execution-lock/queue metadata,
- `screen`: what the run changed (above), and
- any adapter notes.

When execution fails, the error payload can include the failing action index. If waiting for the execution lock times out, the error payload includes `execution_lock`, `holder`, and queue-depth details.
