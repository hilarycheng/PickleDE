"""Assert real GTK selection and text after native key and pointer events."""
import time


def chord(*codes):
    return "".join(f"key {k} 1\n" for k in codes) + "".join(f"key {k} 0\n" for k in reversed(codes))


def exercise(root, trace, send, wait, windows):
    (root / "observe-selection").touch()
    # Let the previous launcher release its per-display lock after unmapping.
    time.sleep(.2)
    ctrl, shift, home, end = 29, 42, 102, 107
    select = chord(ctrl, 30)
    clear = select + chord(14)
    start = trace.stat().st_size

    def observe(keys, text, index=0, title=None):
        offset = trace.stat().st_size if keys else start
        send(keys)
        def latest():
            lines = [line for line in trace.read_text()[offset:].splitlines() if line.startswith("selection|")]
            if lines:
                _, row, y, query, first = lines[-1].split("|")
                if (query, int(row)) == (text, index) and (not title or title == first):
                    return int(y)
        wait(latest)
        time.sleep(.10)
        if latest() is None:
            last = [s for s in trace.read_text().splitlines() if s.startswith("selection|")][-1]
            raise AssertionError(f"SP14/SP18 expected row {index} for {text!r}, observed {last}")
        return latest()

    send(chord(125, 25))
    win, = wait(windows)
    y = observe("", "", title="Example 0007")
    assert y > 0
    x, top, width, _ = win["rect"]
    send(f"move {x+width//2} {top+y-1}\n")
    observe(f"move {x+width//2} {top+y}\n", "", 2)
    observe(chord(18), "e", title="Example 0007")
    observe(chord(108), "e", 1)
    observe(chord(45), "ex", title="Example 0007")
    observe(chord(108), "ex", 1)
    observe(chord(14), "e")
    observe(chord(108), "e", 1)
    observe(clear, "", title="Example 0007")
    observe(chord(44), "z", title="Zebra")
    observe(select + chord(18), "e")
    observe(chord(45), "ex")
    for copy, paste in [(chord(ctrl, 46), chord(ctrl, 47)), (chord(ctrl, 110), chord(shift, 110))]:
        send(select + copy)
        time.sleep(.08)
        observe(chord(14), "")
        observe(paste, "ex")
    for cut in (chord(ctrl, 45), chord(shift, 111)):
        observe(select + cut, "")
        observe(chord(ctrl, 47), "ex")
    for move in (chord(home) + chord(shift, end), chord(end) + chord(shift, home),
                 chord(ctrl, 105) + chord(ctrl, shift, 106),
                 chord(home) + chord(ctrl, 106) + chord(ctrl, shift, 105)):
        observe(move + chord(18), "e")
        observe(chord(45), "ex")
    observe(chord(shift, 105) + chord(14), "e")
    observe(chord(home) + chord(shift, 106) + chord(14), "")
    observe(chord(18) + chord(45), "ex")
    observe(chord(home) + chord(ctrl, 111), "")
    observe(chord(ctrl, 44), "ex")
    observe(chord(ctrl, shift, 44), "")
    observe(chord(18) + chord(45), "ex")
    observe(chord(ctrl, 14), "")
    send(chord(1))
    wait(lambda: not windows())
