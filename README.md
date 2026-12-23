# Tendril

Eyes and hands on a desktop, for agents. Tendril finds a window, takes a picture of it,
reads its controls, then types, clicks and scrolls. It works on Linux, macOS, Windows and
Android, here or on another machine.

It is one Rust program. There is no daemon and no session: every command stands alone.

| Before | After one `run`, with what it changed |
| --- | --- |
| ![An empty form](site/assets/shots/form-before.png) | ![The form filled in, with a red box round each change](site/assets/shots/form-filled.png) |

```sh
tendril list                                     # windows, displays and cameras, with their ids
tendril --window 0xe00003 capture -o before.png  # a picture of one
tendril --window 0xe00003 run -o after.png \
  'fill("Trail", "Ridge loop"), fill("Distance", "14 km")'
```

## Install

```sh
nix profile install github:harryaskham/tendril                                 # Linux, macOS
cargo install --locked --git https://github.com/harryaskham/tendril tendril    # and Windows
```

[Releases](https://github.com/harryaskham/tendril/releases) have binaries for Linux
(x86-64, ARM) and macOS (Apple silicon). `tendril update` fetches the newest.

macOS asks for **Screen Recording** before Tendril can see, and **Accessibility** before it
can type. `tendril permissions` says what is missing. Cameras need `ffmpeg`.

## Use it

| To | Run |
| --- | --- |
| See what there is | `tendril list` |
| Take a picture | `tendril --window ID capture -o shot.png` (or `--display`, `--camera`) |
| Read the buttons and fields | `tendril --window ID list-elements` |
| Type | `tendril --window ID run 'send("hello"), Return'` |
| Use the mouse | `tendril --window ID run 'lclick(72,354), scroll(220,420,8)'` |
| Press a button | `tendril --window ID run 'click("Save")'` |
| Fill in a field | `tendril --window ID run 'fill("Title", "Ridge loop")'` |
| See what that changed | the first line of `run` says; `-o after.png` shows it in red boxes |
| Do any of it elsewhere | add `--remote user@host`, `--wsl-tunnel` or `--android SERIAL` |

Add `--json` for structured results and errors.

On a desktop someone is using, they go first. A run waits until they have paused, and a red
edge round the window says which agent is acting and what it is doing. Any key or the mouse
stops it. Focus and the pointer go back afterwards. (macOS and X11.)
 If two controls are called Save, or none is, it presses nothing
and lists what it found. It refuses text that looks like a mistyped command.

## From an agent

```json
{ "mcpServers": { "tendril": { "command": "tendril", "args": ["mcp", "stdio"] } } }
```

The tools take the same arguments as the commands. Pictures come back as images, and `run`
sends the new one with a red box round each change, or says that nothing changed.

## More

- [Documentation](https://a.skh.am/tendril/): the guide, each platform, the MCP tools and every flag
- [Longer guides](docs/src/index.md), including [a private screen for an agent](docs/src/headless-micro-environment.md)
- [Working on Tendril](docs/src/development.md) · [Changelog](CHANGELOG.md) · [Specification](SPEC.md)

MIT licensed.
