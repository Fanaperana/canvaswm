#!/usr/bin/env python3
"""Precise pointer/keyboard input for the test VM via QMP (absolute coords).

    scripts/vm/pointer.py move X Y            # screen pixels
    scripts/vm/pointer.py click X Y [left|middle|right]
    scripts/vm/pointer.py drag X1 Y1 X2 Y2 [steps]
    scripts/vm/pointer.py scroll X Y N        # N>0 = wheel down, N<0 = up
    scripts/vm/pointer.py key down|up QCODE   # e.g. key down alt

Screen size comes from CANVASWM_VM_XRES / CANVASWM_VM_YRES (1280x800).
HMP's mouse_move is relative-ish and imprecise; this is exact.
"""
import json
import os
import socket
import sys
import time

W = int(os.environ.get("CANVASWM_VM_XRES", 1280))
H = int(os.environ.get("CANVASWM_VM_YRES", 800))
SOCK = os.path.join(
    os.environ.get("CANVASWM_VM_DIR", os.path.expanduser("~/canvaswm-vm")), "qmp.sock"
)


class Qmp:
    def __init__(self):
        self.s = socket.socket(socket.AF_UNIX)
        self.s.connect(SOCK)
        self.f = self.s.makefile("rw")
        self.f.readline()  # greeting
        self.cmd("qmp_capabilities")

    def cmd(self, name, **args):
        self.f.write(json.dumps({"execute": name, "arguments": args}) + "\n")
        self.f.flush()
        while True:
            r = json.loads(self.f.readline())
            if "error" in r:
                sys.exit(f"QMP error: {r['error']}")
            if "return" in r:
                return r["return"]

    def send(self, *events):
        self.cmd("input-send-event", events=list(events))


def pos(x, y):
    sx = int(float(x) * 0x7FFF / max(W - 1, 1))
    sy = int(float(y) * 0x7FFF / max(H - 1, 1))
    return [
        {"type": "abs", "data": {"axis": "x", "value": sx}},
        {"type": "abs", "data": {"axis": "y", "value": sy}},
    ]


def btn(name, down):
    return {"type": "btn", "data": {"down": down, "button": name}}


def main(argv):
    q = Qmp()
    op = argv[0] if argv else "help"
    if op == "move":
        q.send(*pos(argv[1], argv[2]))
    elif op == "click":
        b = argv[3] if len(argv) > 3 else "left"
        q.send(*pos(argv[1], argv[2]))
        time.sleep(0.05)
        q.send(btn(b, True))
        time.sleep(0.05)
        q.send(btn(b, False))
    elif op == "drag":
        x1, y1, x2, y2 = map(float, argv[1:5])
        steps = int(argv[5]) if len(argv) > 5 else 20
        q.send(*pos(x1, y1))
        time.sleep(0.05)
        q.send(btn("left", True))
        for i in range(1, steps + 1):
            t = i / steps
            q.send(*pos(x1 + (x2 - x1) * t, y1 + (y2 - y1) * t))
            time.sleep(0.016)
        q.send(btn("left", False))
    elif op == "scroll":
        q.send(*pos(argv[1], argv[2]))
        n = int(argv[3])
        b = "wheel-down" if n > 0 else "wheel-up"
        for _ in range(abs(n)):
            q.send(btn(b, True))
            q.send(btn(b, False))
            time.sleep(0.03)
    elif op == "key":
        q.send({"type": "key", "data": {"down": argv[1] == "down",
                                         "key": {"type": "qcode", "data": argv[2]}}})
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main(sys.argv[1:])
