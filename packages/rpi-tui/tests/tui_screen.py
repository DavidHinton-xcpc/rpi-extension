"""Read the fixed-size terminal frames emitted by rpi's diff renderer."""

import re
import unicodedata

CONTROL = re.compile(rb"\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b\[[0-?]*[ -/]*[@-~]")


def rendition(state, parameters):
    """Apply the SGR attributes emitted by the shared terminal widgets."""
    attrs = dict(state)
    codes = [int(token or 0) for token in parameters.split(b";")]
    while codes:
        code = codes.pop(0)
        if code == 0:
            attrs.clear()
        elif code in (38, 48):
            count = 2 if codes[0] == 5 else 4
            attrs[code] = tuple(codes[:count])
            del codes[:count]
        elif 30 <= code <= 37 or 90 <= code <= 97:
            attrs[38] = code
        elif 40 <= code <= 47 or 100 <= code <= 107:
            attrs[48] = code
        elif code in (39, 49):
            attrs.pop(code - 1, None)
        elif code == 22:
            attrs.pop(1, None)
            attrs.pop(2, None)
        elif 23 <= code <= 29:
            attrs.pop(code - 20, None)
        else:
            attrs[code] = True
    return tuple(sorted(attrs.items()))


def screen(output, rows, width, *, styles=False):
    """Replay cursor addressing, erase and text for the PTY fixture."""
    lines = [[" "] * width for _ in range(rows)]
    row = col = pos = 0
    style = ()
    colors = [[()] * width for _ in range(rows)] if styles else None

    def draw(chunk):
        nonlocal row, col
        for char in chunk.decode(errors="replace"):
            if char == "\r":
                col = 0
            elif char == "\n":
                row += 1
            elif char >= " " and not unicodedata.combining(char):
                cells = 2 if unicodedata.east_asian_width(char) in ("F", "W") else 1
                if row < rows and col < width:
                    lines[row][col] = char
                    if styles:
                        colors[row][col] = style
                    if cells == 2 and col + 1 < width:
                        lines[row][col + 1] = ""
                        if styles:
                            colors[row][col + 1] = style
                col += cells

    for match in CONTROL.finditer(output):
        draw(output[pos:match.start()])
        seq = match.group()
        pos = match.end()
        if not seq.startswith(b"\x1b[") or not re.fullmatch(b"[0-9;]*", seq[2:-1]):
            continue
        op = seq[-1:]
        if op == b"m":
            if styles:
                style = rendition(style, seq[2:-1])
            continue
        a, b = ([int(x or b"0") for x in seq[2:-1].split(b";")] + [0])[:2]
        if op in (b"H", b"f"):
            row, col = max(0, a - 1), max(0, b - 1)
        elif op == b"G":
            col = max(0, a - 1)
        elif op == b"C":
            col += max(a, 1)
        elif op == b"D":
            col = max(0, col - max(a, 1))
        elif op == b"A":
            row = max(0, row - max(a, 1))
        elif op == b"B":
            row += max(a, 1)
        elif op == b"K" and row < rows:
            if a == 2:
                lines[row] = [" "] * width
                if styles:
                    colors[row] = [()] * width
            elif a == 0:
                lines[row][col:] = [" "] * max(0, width - col)
                if styles:
                    colors[row][col:] = [()] * max(0, width - col)
        elif op == b"J" and a == 0 and row < rows:
            # ED(0) erases from the cursor through the bottom, including
            # the last cell when a full-width write has wrap pending.
            start = min(col, width - 1)
            lines[row][start:] = [" "] * (width - start)
            if styles:
                colors[row][start:] = [()] * (width - start)
            for index in range(row + 1, rows):
                lines[index] = [" "] * width
                if styles:
                    colors[index] = [()] * width
        elif op == b"J" and a == 2:
            lines = [[" "] * width for _ in range(rows)]
            if styles:
                colors = [[()] * width for _ in range(rows)]
    draw(output[pos:])
    if styles:
        return colors
    return ["".join(line).rstrip() for line in lines], (row, col)
