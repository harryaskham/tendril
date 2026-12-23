# Accessibility element contract

Tendril exposes platform-native accessibility metadata through the same stateless
`list-elements` and `run` workflow on every desktop stack:

1. Discover a target with `tendril list --json`.
2. Discover semantic elements with `tendril --window <id> list-elements --json`
   or `tendril --display <id> list-elements --json`.
3. Work a control with `tendril --window <id> run 'click("Save")'` or
   `'fill("Title", "Ridge loop")'`, by its name or by its id.

An ID says what the control is, not where it stands in the list. It is made from
the target, role and name, and for controls that are alike in all three also from
their number and place. It stays the same when other controls come and go, and
when the control moves. It stops matching when the control goes or changes, and
`run` then refuses it. `run` lists the elements again for each name or ID, finds
the one match, takes the middle of the part inside the target, and sends an
ordinary pointer click. If there is not exactly one match it sends nothing and
returns what it found; see [`run`](../cli/run.md#controls-by-name).

## Output shape

Each element uses the shared `ElementDescriptor` JSON shape:

| Field | Meaning |
|---|---|
| `id` | What `click(<id>)`, `press(<id>)` and `element(<id>)` take, such as `@k7q2xd`. Windows and Android give their own. |
| `role` | Normalized semantic role, lower-case with spaces/dashes converted to underscores. |
| `name` | What the control says, or what its label says. |
| `description` | Optional accessibility description. |
| `value` | What a field holds (its first 200 characters on Linux), or the value of a slider. |
| `bounds` | Optional source-space screen bounds. Bounds are required for element-click resolution. |
| `target` | The window/display selector that should be used for follow-up commands. |
| `path` | Hierarchical ancestry labels ending in the element name. |
| `actions` | Semantic actions reported by the backend plus `click`/`press` when bounds are clickable. |
| `app_name` / `process_id` | Best-effort owning application metadata. |

## Role taxonomy

Backends should preserve useful native semantics while normalizing spelling into a
portable vocabulary. Current common roles include:

- `window`, `application`, `frame`, `dialog`, `panel`
- `push_button`, `toggle_button`, `radio_button`, `check_box`
- `text`, `entry`, `password_text`, `label`, `paragraph`
- `list`, `list_item`, `table`, `table_cell`, `tree`, `tree_item`
- `menu`, `menu_item`, `menu_bar`, `combo_box`
- `slider`, `scroll_bar`, `progress_bar`, `spin_button`
- `link`, `image`, `icon`, `separator`, `status_bar`

Unknown native roles are still emitted after normalization rather than discarded.
Consumers should treat role strings as hints, not as an exhaustive enum.

## Platform backends

### macOS

The macOS backend uses the Accessibility API for window contents. It queries the
target process, walks `AXChildren`, emits `AXRole`/`AXTitle`/`AXDescription` and
screen-space `AXPosition`/`AXSize`, then relies on the shared input resolver for
clicks. A field takes the name of its label, or its placeholder.

### Linux/X11

The X11 backend first tries the same AT-SPI accessibility bus used by the
Wayland path, walking `org.a11y.atspi.Accessible` trees and filtering elements to
the requested window/display bounds. When AT-SPI is unavailable or an X11
application does not publish accessibility metadata, Tendril falls back to the X
window tree via `xwininfo` as a pragmatic surface-level element source. Both
paths follow the same output shape and click resolver contract.

### Linux/Wayland

The Wayland backend uses AT-SPI on the accessibility bus:

- It reads `AT_SPI_BUS_ADDRESS` when present or asks `org.a11y.Bus.GetAddress`
  on the session bus.
- It walks each application under the registry's root object,
  `/org/a11y/atspi/accessible/root`. Controls that are not showing are left out.
- For window-scoped listing, applications are matched by the process at the other
  end of the bus; when either process ID is unknown, elements are filtered by
  target bounds.
- For display-scoped listing, all accessible applications with bounds intersecting
  the display are included.
- Bounds come from `org.a11y.atspi.Component.GetExtents` in screen coordinates.
  The shared `run` resolver converts those into target-relative pointer clicks.

If AT-SPI is unavailable or an application does not publish accessibility
metadata, Tendril falls back to compositor-discovered surface roots and includes a
note in the `list-elements` output.

## DSL interaction contract

```bash
tendril --window <id> run 'click("Save", button)'
tendril --window <id> run 'click(@k7q2xd)'
tendril --window <id> run 'fill("Title", "Ridge loop")'
```

A kind is a role, or one of `button`, `field`, `checkbox`, `radiobutton`, `link`,
`tab`, `menuitem`, `listitem` and `label`, which cover the names platforms use.

After a control is found, the backend receives only ordinary pointer/keyboard
DSL actions. This keeps platform-specific accessibility discovery separate from
input dispatch and lets Wayland reuse the existing `ydotool`/`wtype` input
backends for click and text entry.
