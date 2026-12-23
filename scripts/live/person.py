#!/usr/bin/env python3
"""Be the person at the desktop: press a key or move the mouse, as their own hands would.

  person.py key|mouse SECONDS

Tendril has to tell this from its own input. On X11 the events come from the real keyboard and mouse
of the private display, not from XTEST's. On macOS they come from a process that is not Tendril.
Prints a line at the first touch.
"""

from __future__ import annotations

import ctypes as c
import subprocess
import sys
import time


class Device(c.Structure):
    _fields_ = [
        ("id", c.c_int), ("name", c.c_char_p), ("use", c.c_int), ("attachment", c.c_int),
        ("enabled", c.c_int), ("class_count", c.c_int), ("classes", c.c_void_p),
    ]


def x11(what: str, until: float) -> None:
    x, xtst, xi = (c.CDLL(name) for name in ("libX11.so.6", "libXtst.so.6", "libXi.so.6"))
    x.XOpenDisplay.restype = xi.XOpenDevice.restype = c.c_void_p
    xi.XIQueryDevice.restype = c.POINTER(Device)
    display = c.c_void_p(x.XOpenDisplay(None))
    count = c.c_int()
    devices = xi.XIQueryDevice(display, 0, c.byref(count))
    name = b"Xvfb keyboard" if what == "key" else b"Xvfb mouse"
    number = next(devices[i].id for i in range(count.value) if devices[i].name == name)
    device = c.c_void_p(xi.XOpenDevice(display, c.c_ulong(number)))
    place, has_touched = 40, False
    while True:
        if what == "key":
            pause_key = 127
            for down in (1, 0):
                xtst.XTestFakeDeviceKeyEvent(display, device, pause_key, down, None, 0, 0)
        else:
            place += 3
            axes = (c.c_int * 2)(place, place)
            xtst.XTestFakeDeviceMotionEvent(display, device, 0, 0, axes, 2, 0)
        x.XSync(display, 0)
        if not has_touched:
            print("touched", flush=True)
        has_touched = True
        if time.monotonic() > until:
            return
        time.sleep(0.1)


MAC = """
ObjC.import('CoreGraphics');
function run(argv) {
  const until = Date.now() + 1000 * Number(argv[1]);
  let place = 40;
  let hasTouched = false;
  do {
    if (argv[0] === 'key') {
      const f13 = 105;
      for (const down of [true, false])
        $.CGEventPost($.kCGHIDEventTap, $.CGEventCreateKeyboardEvent(null, f13, down));
    } else {
      place += 3;
      $.CGEventPost($.kCGHIDEventTap, $.CGEventCreateMouseEvent(
        null, $.kCGEventMouseMoved, $.CGPointMake(place, place), $.kCGMouseButtonLeft));
    }
    if (!hasTouched) $.NSFileHandle.fileHandleWithStandardOutput.writeData($('touched\\n').dataUsingEncoding($.NSUTF8StringEncoding));
    hasTouched = true;
    delay(0.1);
  } while (Date.now() < until);
}
"""


def main() -> None:
    what, seconds = sys.argv[1], float(sys.argv[2])
    if sys.platform == "darwin":
        subprocess.run(["osascript", "-l", "JavaScript", "-", what, str(seconds)], input=MAC, text=True, check=True)
    else:
        x11(what, time.monotonic() + seconds)


if __name__ == "__main__":
    main()
