#!/usr/bin/env bash
# Run scripts/live/check.py on a private X display. Needs Xvfb, openbox, dbus and Python with GTK 3;
# `nix build .#checks.x86_64-linux.live` brings its own.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
out="${1:-tendril-artifacts/live}"

if [[ -z "${TENDRIL_LIVE_BUS:-}" ]]; then
  export TENDRIL_LIVE_BUS=1
  exec dbus-run-session ${DBUS_SESSION_CONFIG:+--config-file="$DBUS_SESSION_CONFIG"} -- bash "${BASH_SOURCE[0]}" "$@"
fi

unset WAYLAND_DISPLAY
export XDG_SESSION_TYPE=x11 GDK_BACKEND=x11 NO_AT_BRIDGE=0
number_file="$(mktemp)"
trap 'kill $(jobs -p) 2>/dev/null || true; rm -f "$number_file"' EXIT
Xvfb -displayfd 3 -screen 0 1280x800x24 -nolisten tcp 3>"$number_file" >/dev/null 2>&1 &
for _ in $(seq 600); do
  number="$(<"$number_file")"
  [[ -n "$number" ]] && break
  sleep 0.1
done
export DISPLAY=":$number"
openbox >/dev/null 2>&1 &
sleep 1
python3 -u "$here/check.py" "$out"
