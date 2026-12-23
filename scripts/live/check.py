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
import tempfile
import time
import zlib
from collections.abc import Callable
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

    def __init__(self, env: dict | None = None) -> None:
        self.process = subprocess.Popen(
            [TENDRIL, "mcp", "stdio"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, env=env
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


def until(what: str, is_so: Callable[[], object]) -> None:
    """Wait for something, however slow the machine is."""
    for _ in range(100):
        if is_so():
            return
        time.sleep(0.1)
    raise SystemExit(f"this did not happen: {what}")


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
        return data("--window", self.id, "run", *options, actions).get("screen", {})

    def refused(self, actions: str) -> dict:
        return refusal("--window", self.id, "run", actions)

    def still(self) -> dict:
        """Come to the front and let every glow fade: run until a run changes nothing."""
        for place in range(5, 17):
            seen = self.run(f"move({place},{place})")
            if not seen["changed"]:
                break
        return seen

    def says(self, text: str) -> bool:
        return any(c["name"] == text for c in self.controls())


def pictures(window: Window) -> None:
    window.still()
    data("--window", window.id, "capture", *FULL, "-o", str(OUT / "before.png"))
    filled = window.run(
        'fill("Trail", "Ridge loop"), fill("Distance", "14 km"), fill("Notes", "Fog lifted at the saddle")',
        *FULL, "-o", str(OUT / "filled.png"),
    )
    expect("three filled fields give three boxes", len(filled["changes"]) == 3, filled)
    expect("the commands print no base64", "image_base64" not in filled["picture"], filled["picture"])
    expect("the picture is in the file", (OUT / "filled.png").read_bytes()[:8] == b"\x89PNG\r\n\x1a\n")

    # A service that runs agents on a Mac may not search /usr/sbin, where `screencapture` is.
    short = {**os.environ, "PATH": "/usr/bin:/bin"}
    capture = [TENDRIL, "--json", "--window", window.id, "capture", "-o", str(OUT / "short-path.png")]
    done = subprocess.run(capture, capture_output=True, text=True, timeout=60, env=short)
    expect("a picture needs no long PATH", json.loads(done.stdout)["status"] == "success", done.stdout[:2000])

    nothing = window.still()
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

    window.still()
    nothing = client.call("run", window=window.id, input_definition="move(4,4)")
    expect("no picture when nothing changed", len(nothing["content"]) == 1, nothing["structuredContent"])

    refused = client.call("run", window=window.id, input_definition='click("Sav")')
    text = refused["content"][0]["text"]
    expect("over MCP, a wrong name gets the right ones", refused["isError"] and '"Save"' in text.replace("\\", ""), text)
    client.close()


def named_x11_screen(window: Window) -> None:
    """A server that sees a Wayland desktop, asked for an X11 screen by name."""
    env = {**os.environ, "XDG_SESSION_TYPE": "wayland", "WAYLAND_DISPLAY": "wayland-9"}
    screen = env.pop("DISPLAY")
    client = Mcp(env)
    picture = client.call("capture", window=window.id, x11_display=screen)
    kinds = [block["type"] for block in picture["content"]]
    expect("an X11 screen can be named beside a Wayland desktop", kinds == ["text", "image"], picture)
    client.close()


def names(form: subprocess.Popen, window: Window) -> None:
    window.run('fill("Trail", "Lake path")\nclick("save", button)')
    expect("fill replaces what was there", window.says("Saved Lake path"), window.controls())

    save = window.control("Save")
    form.send_signal(signal.SIGUSR1)
    until("Discard appears", lambda: window.says("Discard"))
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
    until("a second Save appears", lambda: sum(c["name"] == "Save" for c in window.controls()) == 2)
    before = window.control("Trail", "text", "textfield")["value"]
    two = window.refused('fill("Trail", "Quarry"), click("Save")')
    expect("two of a name are refused, with both", two["code"] == "control_ambiguous" and len(two["details"]["found"]) == 2, two)
    after = window.control("Trail", "text", "textfield")["value"]
    did_nothing = before == after != "Quarry" and two["details"]["actions_done"] == 0
    expect("and the refused run typed nothing first", did_nothing, [before, after, two])
    window.run('fill("Trail", "Quarry"), send("!")')
    window.run(f'click({two["details"]["found"][0]["id"]})')
    expect("one of the two can then be pressed", window.says("Saved Quarry!"), window.controls())
    print(two["message"])

    form.send_signal(signal.SIGHUP)
    until("Old log opens", lambda: any("Old log" in (t.get("title"), t.get("name")) for t in data("list")["targets"]))
    window.run('fill("Trail", "Birch steps")', *FULL, "-o", str(OUT / "from-under.png"))
    trail = window.control("Trail", "text", "textfield")
    expect("a window under another of its program is brought up and used", trail["value"] == "Birch steps", window.controls())


class Person:
    """Someone at the desktop, who presses a key or moves the mouse for a while."""

    def __init__(self, what: str, seconds: float) -> None:
        libraries = {"LD_LIBRARY_PATH": os.environ["X11_LIBS"]} if "X11_LIBS" in os.environ else {}
        self.process = subprocess.Popen(
            [sys.executable, str(Path(__file__).with_name("person.py")), what, str(seconds)],
            env={**os.environ, **libraries}, stdout=subprocess.PIPE,
        )
        self.process.stdout.readline()  # their first touch

    def __enter__(self) -> Person:
        return self

    def __exit__(self, *_: object) -> None:
        if self.process.wait(timeout=30):
            raise SystemExit("the person could not touch anything")


def begin(window: Window, actions: str, *options: str) -> subprocess.Popen:
    return subprocess.Popen(
        [TENDRIL, "--json", "--window", window.id, "run", *options, actions], stdout=subprocess.PIPE
    )


def answer_of(run: subprocess.Popen) -> dict:
    return json.loads(run.communicate(timeout=60)[0])


def reds(picture: Path, window: Window) -> list[tuple[int, int]]:
    """Every fourth pixel in and round a window that has the red of the edge."""
    bounds = next(t for t in data("list")["targets"] if t["id"] == window.id)["bounds"]
    margin = 40
    raw = picture.read_bytes()
    width, height = (int.from_bytes(raw[i:i + 4], "big") for i in (16, 20))
    size = {2: 3, 6: 4}[raw[25]]
    at, packed = 8, b""
    while at < len(raw):
        length = int.from_bytes(raw[at:at + 4], "big")
        if raw[at + 4:at + 8] == b"IDAT":
            packed += raw[at + 8:at + 8 + length]
        at += length + 12
    lines, stride = zlib.decompress(packed), width * size
    above, found = bytearray(stride), []
    for y in range(height):
        kind, line = lines[y * (stride + 1)], bytearray(lines[y * (stride + 1) + 1:(y + 1) * (stride + 1)])
        for x in range(stride if kind else 0):
            left = line[x - size] if x >= size else 0
            corner = above[x - size] if x >= size else 0
            near = min((abs(above[x] - corner), 0, left), (abs(left - corner), 1, above[x]),
                       (abs(left + above[x] - 2 * corner), 2, corner))[2]
            line[x] = (line[x] + (0, left, above[x], (left + above[x]) // 2, near)[kind]) & 255
        if y % 4 == 0:
            for x in range(0, width, 4):
                red, green, blue = line[x * size:x * size + 3]
                close = (-margin < x - bounds["x"] < bounds["width"] + margin) and (-margin < y - bounds["y"] < bounds["height"] + margin)
                if close and red > 170 and green < 90 and blue < 90:
                    found.append((x, y))
        above = line
    return found


def you_first(window: Window) -> None:
    screen = next(t["id"] for t in data("list")["targets"] if t["kind"] == "display")
    with Person("key", 2):
        time.sleep(0.6)
        waited = data("--window", window.id, "run", 'fill("Trail", "Night walk")').get("waited_for_person_ms", 0)
    # They touch for about another second, and then it takes three of quiet.
    expect("a run waits until the person has paused", waited > 3500, waited)
    trail = window.control("Trail", "text", "textfield")
    expect("and then does what it was asked", trail["value"] == "Night walk", trail)
    waits = [
        data("--window", window.id, "run", *options, f'fill("Distance", "{distance}")').get("waited_for_person_ms", 0)
        for distance, options in (("1 km", ()), ("2 km", ("--no-picture",)), ("3 km", ()))
    ]
    expect("another run's keys are not the person's", waits == [0, 0, 0], waits)

    with tempfile.TemporaryDirectory() as settings:
        Path(settings, "config.yaml").write_text("person:\n  patience_ms: 700\n")
        os.environ["TENDRIL_CONFIG_DIR"] = settings
        with Person("mouse", 4):
            time.sleep(0.6)  # a touch right after a run could still be the run's own
            busy = window.refused('fill("Trail", "Barged in")')
        del os.environ["TENDRIL_CONFIG_DIR"]
    expect("a run that waited long is told, and does nothing", busy["code"] == "person_busy", busy)
    print(busy["message"])
    time.sleep(3)

    long = "The path climbs through birch and then larch to a wide shoulder. " * 160
    run = begin(window, f'fill("Notes", "{long}")', "--agent", "Birch", "--doing", "filling in the trail log")

    def note() -> str:
        return next((c.get("value") or "" for c in window.controls() if c["name"] == "Notes" and c["role"] in ("text", "textfield")), "")

    until("the notes are being typed", lambda: note().startswith(long[:12]))
    listed = data("list")["targets"]
    data("--display", screen, "capture", *FULL, "-o", str(OUT / "edge.png"))
    with Person("key", 0):
        stopped = answer_of(run)
    expect("a key stops a run", stopped["status"] == "error" and stopped["error"]["code"] == "stopped_by_person", stopped)
    print(stopped["error"]["message"])
    typed = note()
    expect("in the middle of its text", long.startswith(typed) and 0 < len(typed) < len(long), typed)
    data("--display", screen, "capture", *FULL, "-o", str(OUT / "edge-gone.png"))
    red, after = reds(OUT / "edge.png", window), reds(OUT / "edge-gone.png", window)
    expect("a red edge is round the window while it runs", len(red) > 200, len(red))
    # A Mac's own close button is red.
    expect("and goes with it", len(after) < 40, after)
    expect("the edge is not in the list", not any("tendril" in json.dumps(t).lower() for t in listed), listed)

    time.sleep(3)
    run = begin(window, 'fill("Trail", "Alder loop"), wait(20000), fill("Distance", "99 km")')
    until("the first field is filled", lambda: window.control("Trail", "text", "textfield").get("value") == "Alder loop")
    time.sleep(0.5)
    started = time.monotonic()
    with Person("mouse", 0.3):
        stopped = answer_of(run)
    took = time.monotonic() - started
    code = stopped.get("error", {}).get("code")
    expect("the mouse stops a run that is waiting", code == "stopped_by_person" and took < 7, [took, stopped])
    expect("and it says how far it got", stopped["error"]["details"]["actions_done"] == 1, stopped)
    time.sleep(3)

    def fields() -> dict:
        return {c["name"]: c.get("value") for c in window.controls() if c["role"] in ("text", "textfield")}

    expect("nothing after that was done", (fields()["Trail"], fields()["Distance"]) == ("Alder loop", "3 km"), fields())
    window.run('fill("Notes", "dry"), fill("Distance", "9 km")')
    expect("the next run works as before", (fields()["Notes"], fields()["Distance"]) == ("dry", "9 km"), fields())
    whole = data("--display", screen, "run", "move(6,6), wait(300), move(7,7)")["screen"]
    # A Mac's menu bar has a clock, and a dot while something takes pictures of the screen.
    in_menu_bar = [c for c in whole["changes"] if c["y"] + c["height"] < 32 and c["width"] < 200]
    expect("the edge is no change on the screen", whole["changes"] == in_menu_bar, whole)


def titles(window: Window) -> None:
    """With "Trail log" and "Old log" both open."""
    def trail() -> str:
        return window.control("Trail", "text", "textfield")["value"]

    ran = data("--window", "Trail log", "run", "--no-picture", 'fill("Trail", "By title")')
    expect("a window is used by its title", ran["target"]["id"] == window.id and trail() == "By title", ran)
    seen = data("--window", "trail", "list-elements")
    expect("part of a title is enough to look", seen["target"]["id"] == window.id, seen["target"])
    part = refusal("--window", "trail", "run", 'fill("Trail", "By part")')
    offered = [found["id"] for found in part["details"]["found"]]
    expect("and not to act", part["code"] == "target_not_found" and offered == [window.id] and trail() == "By title", part)
    two = refusal("--window", "log", "capture")
    expect("two windows that fit are both given back", two["code"] == "target_ambiguous" and len(two["details"]["found"]) == 2, two)
    print(two["message"])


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
        if sys.platform == "linux":
            named_x11_screen(window)
        names(form, window)
        you_first(window)
        titles(window)
        closing(form, window)
    finally:
        form.kill()


if __name__ == "__main__":
    main()
