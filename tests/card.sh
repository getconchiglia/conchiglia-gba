#!/bin/sh
# Puts into build/card, and into build/conchiglia-gba-test.zip, what a test on a console needs:
# the program, the same with `measure`, and a game that checks and measures. See docs/TESTING.md.
# What is in build afterwards is the program for everybody.
set -eu
cd "$(dirname "$0")/.."
tests/games.sh >/dev/null
/bin/rm -rf build/card build/conchiglia-gba-test.zip
mkdir -p build/card/_nds
cp build/games/console.gba build/card/conchiglia-test.gba
./build.sh measure >/dev/null
cp build/conchiglia-gba.nds build/card/conchiglia-gba-measure.nds
./build.sh >/dev/null
cp build/conchiglia-gba.nds build/card/
cat >build/card/_nds/conchiglia-gba.ini <<END
[CONCHIGLIA-GBA]
GBA_PATH = sd:/conchiglia-test.gba
END
(cd build/card && zip -qrX ../conchiglia-gba-test.zip .)
find build/card -type f -exec ls -l {} +
