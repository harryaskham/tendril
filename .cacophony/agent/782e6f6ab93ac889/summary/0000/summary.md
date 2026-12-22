# Session summary — Reliable first keys on keyboardless Wayland seats

## Goal

Make Tendril deliver the first key to a newly attached Wayland keyboard, including when an installed ydotool cannot reach its daemon.

## Bead(s)

- `bd-431a89` — The first key is lost on a Wayland desktop with no keyboard.

## Before state

On an isolated headless Sway 1.12 seat with no keyboards, a Chromium page counted 4 keydowns and 40 keyups from 40 calls to `wtype 7`. Two new CLI tests reproduced the missing delay and the daemon error instead of fallback.

## After state

The same page received 40 presses and 40 releases from 40 Tendril text requests and another 40 of each from key taps. Both runs used real helpers with an unreachable ydotoold socket. All 13 focused unit tests and 3 CLI tests passed. Formatting and diff checks passed.

## Diff summary

- Commit `2f0ac47f9` adds `-s 30` before every wtype invocation's input in `crates/tendril/src/wayland_input.rs`. Keyboard-only requests now retry just the failed action and stay on wtype after a daemon connection error.
- `crates/tendril/tests/integration_flows.rs` adds three Linux CLI tests for exact helper arguments and fallback boundaries. Updated the Wayland validation guide and runtime dependency reference.

## Operator-takeaway

The delay belongs inside wtype, after creation of each virtual keyboard. No extra wait is needed in the calling script. Requests that include pointer actions still require a working ydotoold.
