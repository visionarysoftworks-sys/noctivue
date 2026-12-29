#!/usr/bin/env python3
import time

import pyatspi


def descendants(root):
    pending = [root]
    while pending:
        item = pending.pop()
        yield item
        pending.extend(item[index] for index in range(item.childCount - 1, -1, -1))


deadline = time.monotonic() + 8
while time.monotonic() < deadline:
    desktop = pyatspi.Registry.getDesktop(0)
    nodes = list(descendants(desktop))
    button = any(
        node.name == "Native GTK button"
        and "push button" in node.getRoleName().lower()
        for node in nodes
    )
    surface = any(
        node.name == "Skia custom surface"
        and "image" in node.getRoleName().lower()
        for node in nodes
    )
    if button and surface:
        print("AT-SPI exposes native GTK button and labeled Skia surface")
        raise SystemExit(0)
    time.sleep(0.2)

matching_nodes = [
    (node.name, node.getRoleName())
    for node in nodes
    if node.name in ("Native GTK button", "Skia custom surface")
]
raise SystemExit(
    f"AT-SPI did not expose both the native button and Skia surface; "
    f"matching nodes: {matching_nodes!r}"
)
