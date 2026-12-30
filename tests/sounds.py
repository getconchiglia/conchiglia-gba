#!/usr/bin/env python3
"""Measures the sounds in the log of tests/emulator.sh, and compares their pitch and how loud
they are with what games/src/sound.rs asks for. Usage: tests/sounds.py LOG"""
import re
import sys

RATE = 33513982 / 2 / 1024
# Pitch and level of each, where they are known. The last one is noise.
WANTED = {0: (512, 18100), 1: (0, 0), 2: (440, 8060), 3: (440, 4640), 4: (None, None)}
is_good = True
sounds = {}
for line in open(sys.argv[1], "rb"):
    found = re.match(rb"@@ S (\d+) (\d+) ([0-9a-f]{256})", line)
    if found:
        samples = [int(found[3][i : i + 4], 16) for i in range(0, 256, 4)]
        samples = [s - 65536 if s >= 32768 else s for s in samples]
        sounds.setdefault(int(found[1]), []).extend(samples)
for number, samples in sorted(sounds.items()):
    middle = sum(samples) / len(samples)
    level = (sum((s - middle) ** 2 for s in samples) / len(samples)) ** 0.5
    # How often it goes up through the middle, with some distance against noise.
    crossings, is_low = [], False
    for i, s in enumerate(samples):
        if s < middle - level / 2:
            is_low = True
        elif s > middle + level / 2 and is_low:
            is_low = False
            crossings.append(i)
    pitch, gaps = 0, []
    if len(crossings) > 2:
        gaps = [b - a for a, b in zip(crossings, crossings[1:])]
        pitch = RATE * len(gaps) / (crossings[-1] - crossings[0])
    print(
        f"{number}: {len(samples)} samples, level {level:.0f}, middle {middle:.0f}, "
        f"{pitch:.1f} Hz, periods from {min(gaps, default=0)} to {max(gaps, default=0)}, "
        f"quarters {[max(samples[i:i + 1024], default=0) for i in range(0, 4096, 1024)]}"
    )
    wanted_pitch, wanted_level = WANTED[number]
    if wanted_pitch is not None:
        is_near = abs(pitch - wanted_pitch) <= 2 and abs(level - wanted_level) <= 100
        is_good &= is_near
is_good &= sorted(sounds) == sorted(WANTED)
print("sounds as expected" if is_good else "sounds NOT as expected")
sys.exit(not is_good)
