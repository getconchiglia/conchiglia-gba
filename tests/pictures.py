#!/usr/bin/env python3
"""Makes pictures from the log of tests/emulator.sh, one next to the other, and compares them
with those that have been looked at, whose checksums are in tests/pictures.txt.
Usage: tests/pictures.py LOG OUT.png [--update]. Needs Pillow."""
import hashlib
import pathlib
import re
import sys

from PIL import Image

# Those of the game, and those of the whole screen.
SIZE = [(240, 160), (256, 192)]
pictures = {}
for line in open(sys.argv[1], "rb"):
    found = re.match(rb"@@ P (\d+) (\d+) (\d+) ([0-9a-f]+)", line)
    if not found:
        continue
    number, y, x = (int(found[i]) for i in (1, 2, 3))
    picture = pictures.setdefault(number, Image.new("RGB", SIZE[number >= 20], "magenta"))
    for i in range(len(found[4]) // 4):
        color = int(found[4][i * 4 : i * 4 + 4], 16)
        parts = tuple((color >> shift & 31) * 255 // 31 for shift in (0, 5, 10))
        picture.putpixel((x + i, y), parts)
columns = 3
rows = (len(pictures) + columns - 1) // columns
sheet = Image.new("RGB", (columns * 266, max(rows, 1) * 202), "gray")
for place, number in enumerate(sorted(pictures)):
    sheet.paste(pictures[number], (place % columns * 266 + 5, place // columns * 202 + 5))
sheet.save(sys.argv[2])
known = pathlib.Path(__file__).with_name("pictures.txt")
found = "".join(
    f"{number} {hashlib.sha256(picture.tobytes()).hexdigest()[:16]}\n"
    for number, picture in sorted(pictures.items())
)
if "--update" in sys.argv:
    known.write_text(found)
is_same = found == known.read_text()
print(len(pictures), "pictures,", "as expected" if is_same else "NOT as expected")
sys.exit(not is_same)
