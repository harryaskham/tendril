#!/usr/bin/env python3
"""Drive a real window on a private X display with Tendril, and check what comes back.

  TENDRIL=target/debug/tendril scripts/live/run.sh OUTPUT_DIR

run.sh starts the display, the window manager and the form; this does the rest. The pictures are
left in OUTPUT_DIR to look at.
"""

from __future__ import annotations

import base64
import json
import os
import subprocess
import sys
import time
from pathlib import Path

TENDRIL = os.environ.get("TENDRIL", "tendril")
OUT = Path(sys.argv[1])
FORM = Path(__file__).with_name("form.py")


def tendril(*arguments: str) -> dict:
    done = subprocess.run([TENDRIL, "--json", *arguments], capture_output=True, text=True, timeout=60)
    try:
        return json.loads(done.stdout)
    except json.JSONDecodeError:
        raise SystemExit(f"{arguments}: no answer\n{done.stdout}\n{done.stderr}") from None


def data(*arguments: str) -> dict:
    answer = tendril(*arguments)
    if answer["status"] != "success":
        raise SystemExit(f"{arguments}: {json.dumps(answer['error'], indent=2)}")
    return answer["data"]


def expect(what: str, is_so: bool, seen: object = "") -> None:
    print(("ok   " if is_so else "FAIL ") + what)
    if not is_so:
        raise SystemExit(f"saw: {json.dumps(seen, indent=2, default=str)[:4000]}")


class Mcp:
    """One MCP session over stdio, as an agent's client holds it."""

    def __init__(self) -> None:
        self.process = subprocess.Popen(
            [TENDRIL, "mcp", "stdio"], stdin=subprocess.PIPE, stdout=subprocess.PIPE
        )
        self.next_id = 0
        self.ask("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "check", "version": "1"}})

    def ask(self, method: str, params: dict) -> dict:
        self.next_id += 1
        request = {"jsonrpc": "2.0", "id": self.next_id, "method": method, "params": params}
        self.process.stdin.write(json.dumps(request).encode() + b"\n")
        self.process.stdin.flush()
        return json.loads(self.process.stdout.readline())["result"]

    def call(self, tool: str, **arguments: object) -> dict:
        return self.ask("tools/call", {"name": tool, "arguments": arguments})

    def close(self) -> None:
        self.process.stdin.close()
        self.process.wait(timeout=10)


def open_form() -> tuple[subprocess.Popen, str]:
    form = subprocess.Popen([sys.executable, str(FORM)])
    for _ in range(100):
        for target in data("list")["targets"]:
            if target.get("title") == "Trail log":
                time.sleep(0.5)
                return form, target["id"]
        time.sleep(0.2)
    raise SystemExit(f"the form did not open: {json.dumps(data('list'), indent=2)}")


def field_centres(window: str) -> list[tuple[int, int]]:
    """Where to click, from the picture's own boxes: the form is laid out in rows."""
    size = next(t for t in data("list")["targets"] if t["id"] == window)["bounds"]
    return [(size["width"] - 80, y) for y in (45, 107, 169)]


def pictures(window: str) -> None:
    first, second, third = field_centres(window)
    data("--window", window, "capture", "--max-width", "1024", "--max-height", "1024", "-o", str(OUT / "before.png"))
    filled = data(
        "--window", window, "run", "--max-width", "1024", "--max-height", "1024", "-o", str(OUT / "filled.png"),
        f'lclick({first[0]},{first[1]}), send("Ridge loop"), '
        f'lclick({second[0]},{second[1]}), send("14 km"), '
        f'lclick({third[0]},{third[1]}), send("Fog lifted at the saddle")',
    )["screen"]
    expect("three filled fields give three boxes", len(filled["changes"]) == 3, filled)
    expect("the commands print no base64", "image_base64" not in filled["picture"], filled["picture"])
    expect("the picture is in the file", (OUT / "filled.png").read_bytes()[:8] == b"\x89PNG\r\n\x1a\n")

    nothing = data("--window", window, "run", f"lclick({first[0] + 60},{first[1] + 330})")["screen"]
    expect("a click on empty space changes nothing", nothing["summary"] == "Nothing changed.", nothing)


def mcp_pictures(window: str) -> None:
    client = Mcp()
    picture = client.call("capture", window=window)
    kinds = [block["type"] for block in picture["content"]]
    expect("capture answers with an image", kinds == ["text", "image"], kinds)
    image = base64.b64decode(picture["content"][1]["data"])
    expect("the image is a picture", image[:8] == b"\x89PNG\r\n\x1a\n")
    text = picture["content"][0]["text"] + json.dumps(picture["structuredContent"])
    expect("no base64 text goes with it", picture["content"][1]["data"][:200] not in text and "image_base64" not in text)

    (OUT / "capture.png").write_bytes(image)
    x, y = 60, 231
    saved = client.call("run", window=window, input_definition=f"lclick({x},{y})")
    screen = saved["structuredContent"]["data"]["screen"]
    expect("run waits for a late answer", screen["changed"] and screen["settled"], screen)
    expect("run answers with an image", [b["type"] for b in saved["content"]] == ["text", "image"], screen)
    (OUT / "saved.png").write_bytes(base64.b64decode(saved["content"][1]["data"]))

    client.call("run", window=window, input_definition="move(5,5)")  # the button's glow fades
    nothing = client.call("run", window=window, input_definition="move(5,5)")
    expect("no picture when nothing changed", len(nothing["content"]) == 1, nothing["structuredContent"])
    client.close()


def closing(form: subprocess.Popen, window: str) -> None:
    closed = data("--window", window, "run", "lclick(300,231)")["screen"]
    expect("a window that closes is reported", closed["summary"].startswith("The window closed."), closed)
    form.wait(timeout=10)


def main() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    form, window = open_form()
    try:
        pictures(window)
        mcp_pictures(window)
        closing(form, window)
    finally:
        form.kill()


if __name__ == "__main__":
    main()
