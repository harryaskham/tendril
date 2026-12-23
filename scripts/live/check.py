#!/usr/bin/env python3
"""Drive a real window with Tendril, and check what comes back.

  TENDRIL=target/debug/tendril scripts/live/run.sh OUTPUT_DIR

On Linux run.sh gives this a private X display; on a Mac it uses the screen. The pictures are left
in OUTPUT_DIR to look at.
"""

from __future__ import annotations

import base64
import json
import os
import signal
import subprocess
import sys
import time
from pathlib import Path

TENDRIL = os.environ.get("TENDRIL", "tendril")
OUT = Path(sys.argv[1])
# The form's program: run.sh builds one for macOS.
FORM = os.environ.get("FORM", "").split() or [sys.executable, str(Path(__file__).with_name("form.py"))]
# Room for the window as it is.
FULL = ("--max-width", "1600", "--max-height", "1600")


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


def refusal(*arguments: str) -> dict:
    answer = tendril(*arguments)
    if answer["status"] == "success":
        raise SystemExit(f"{arguments}: this should have been refused\n{json.dumps(answer['data'], indent=2)}")
    return answer["error"]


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
    form = subprocess.Popen(FORM)
    for _ in range(100):
        for target in data("list")["targets"]:
            if "Trail log" in (target.get("title"), target.get("name")):
                time.sleep(1)
                return form, target["id"]
        time.sleep(0.2)
    raise SystemExit(f"the form did not open: {json.dumps(data('list'), indent=2)}")


class Window:
    def __init__(self, window: str) -> None:
        self.id = window

    def controls(self) -> list[dict]:
        return data("--window", self.id, "list-elements")["elements"]

    def control(self, name: str, *roles: str) -> dict:
        found = [c for c in self.controls() if c["name"] == name and (not roles or c["role"] in roles)]
        if len(found) != 1:
            raise SystemExit(f"{name}: {json.dumps(self.controls(), indent=1)}")
        return found[0]

    def middle(self, control: dict) -> tuple[int, int]:
        """Where `run` clicks on a control."""
        window = next(t for t in data("list")["targets"] if t["id"] == self.id)["bounds"]
        place = control["bounds"]
        return (place["x"] - window["x"] + place["width"] // 2, place["y"] - window["y"] + place["height"] // 2)

    def run(self, actions: str, *options: str) -> dict:
        return data("--window", self.id, "run", *options, actions)["screen"]

    def refused(self, actions: str) -> dict:
        return refusal("--window", self.id, "run", actions)

    def says(self, text: str) -> bool:
        return any(c["name"] == text for c in self.controls())


def pictures(window: Window) -> None:
    data("--window", window.id, "capture", *FULL, "-o", str(OUT / "before.png"))
    filled = window.run(
        'fill("Trail", "Ridge loop"), fill("Distance", "14 km"), fill("Notes", "Fog lifted at the saddle")',
        *FULL, "-o", str(OUT / "filled.png"),
    )
    expect("three filled fields give three boxes", len(filled["changes"]) == 3, filled)
    expect("the commands print no base64", "image_base64" not in filled["picture"], filled["picture"])
    expect("the picture is in the file", (OUT / "filled.png").read_bytes()[:8] == b"\x89PNG\r\n\x1a\n")

    window.run("move(5,5)")  # let a glow fade
    nothing = window.run("move(6,6)")
    expect("nothing changed, and it says so", nothing["summary"] == "Nothing changed.", nothing)


def mcp_pictures(window: Window) -> None:
    client = Mcp()
    picture = client.call("capture", window=window.id)
    kinds = [block["type"] for block in picture["content"]]
    expect("capture answers with an image", kinds == ["text", "image"], kinds)
    image = base64.b64decode(picture["content"][1]["data"])
    expect("the image is a picture", image[:8] == b"\x89PNG\r\n\x1a\n")
    text = picture["content"][0]["text"] + json.dumps(picture["structuredContent"])
    expect("no base64 text goes with it", picture["content"][1]["data"][:200] not in text and "image_base64" not in text)
    (OUT / "capture.png").write_bytes(image)

    _, y = window.middle(window.control("Not saved"))
    saved = client.call("run", window=window.id, input_definition='click("Save")', settle_ms=8000)
    screen = saved["structuredContent"]["data"]["screen"]
    answered = any(box["y"] <= y <= box["y"] + box["height"] for box in screen["changes"])
    expect("run waits for a late answer, and boxes it", answered and screen["settled"], screen)
    expect("run answers with an image", [b["type"] for b in saved["content"]] == ["text", "image"], screen)
    (OUT / "saved.png").write_bytes(base64.b64decode(saved["content"][1]["data"]))
    expect("the form saved what was typed", window.says("Saved Ridge loop"), window.controls())

    client.call("run", window=window.id, input_definition="move(5,5)")  # the button's glow fades
    nothing = client.call("run", window=window.id, input_definition="move(6,6)")
    expect("no picture when nothing changed", len(nothing["content"]) == 1, nothing["structuredContent"])

    refused = client.call("run", window=window.id, input_definition='click("Sav")')
    text = refused["content"][0]["text"]
    expect("over MCP, a wrong name gets the right ones", refused["isError"] and '"Save"' in text.replace("\\", ""), text)
    client.close()


def names(form: subprocess.Popen, window: Window) -> None:
    window.run('fill("Trail", "Lake path"), click("save", button)')
    expect("fill replaces what was there", window.says("Saved Lake path"), window.controls())

    save = window.control("Save")
    form.send_signal(signal.SIGUSR1)
    time.sleep(0.5)
    discard = window.control("Discard")
    expect("Discard is where Save was", abs(window.middle(discard)[0] - window.middle(save)[0]) < 30, discard)
    window.run(f'fill("Trail", "Old mill"), click({save["id"]})')
    expect("the id of a button that moved still presses it", window.says("Saved Old mill"), window.controls())
    expect("and not the one in its place", window.says("Discard"), window.controls())

    window.run('click("Discard"), click("Restore")')
    expect("a control may appear during a run", window.says("Restored"), window.controls())
    gone = window.refused(f"click({discard['id']})")
    expect("the id of a button that has gone is refused", gone["code"] == "control_changed", gone)

    form.send_signal(signal.SIGUSR2)
    time.sleep(0.5)
    two = window.refused('fill("Trail", "Quarry"), click("Save")')
    expect("two of a name are refused, with both", two["code"] == "control_ambiguous" and len(two["details"]["found"]) == 2, two)
    window.run('fill("Trail", "Quarry"), send("!")')
    window.run(f'click({two["details"]["found"][0]["id"]})')
    expect("one of the two can then be pressed, and the refused run did nothing", window.says("Saved Quarry!"), window.controls())
    print(two["message"])

    form.send_signal(signal.SIGHUP)
    time.sleep(1)
    window.run('fill("Trail", "Birch steps")', *FULL, "-o", str(OUT / "from-under.png"))
    trail = window.control("Trail", "text", "textfield")
    expect("a window under another of its program is brought up and used", trail["value"] == "Birch steps", window.controls())


def closing(form: subprocess.Popen, window: Window) -> None:
    closed = window.run('click("Close")')
    expect("a window that closes is reported", closed["summary"].startswith("The window closed."), closed)
    form.wait(timeout=10)


def main() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    form, window_id = open_form()
    window = Window(window_id)
    try:
        pictures(window)
        mcp_pictures(window)
        names(form, window)
        closing(form, window)
    finally:
        form.kill()


if __name__ == "__main__":
    main()
