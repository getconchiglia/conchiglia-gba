#!/bin/sh
# Runs in melonDS what the simulator does not know: the pictures, the sound, and the card. Needs
# `./build.sh trace`, tests/games.sh and Pillow.
set -eu
cd "$(dirname "$0")/.."
mkdir -p build/emulator
tests/saves.sh >build/emulator/saves.txt 2>&1 && touch build/emulator/saves.good &
status=0
tests/emulator.sh build/games/check.gba 45 | grep -v '@@ LOADER' || status=1
python3 tests/pictures.py build/emulator/check/log.txt build/emulator/pictures.png || status=1
python3 tests/sounds.py build/emulator/check/log.txt || status=1
wait
cat build/emulator/saves.txt
[ -e build/emulator/saves.good ] || status=1
/bin/rm -f build/emulator/saves.good
exit $status
