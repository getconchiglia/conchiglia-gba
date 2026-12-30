#!/bin/sh
# Runs a game in build/conchiglia-gba.nds, in melonDS, until it prints "@@ END", and shows the
# log. The program has to be built with `./build.sh trace`.
# Usage: tests/emulator.sh GAME.gba [SECONDS]. INI adds lines to the settings. A game that does not
# exist shows what happens then. Several can run at a time, one for each game.
# The emulator gets settings, card and folder of its own in build/emulator: those of the user
# are never touched. AFTER is how many seconds it goes on after the end. With KEEP=1, the card is
# the one of the last time. What is in build/emulator/NAME/card is on the card at the start.
set -eu
cd "$(dirname "$0")/.."
game=$1 seconds=${2:-20}
melonds=${MELONDS:-/Applications/melonDS.app/Contents/MacOS/melonDS}
room=$PWD/build/emulator/$(basename "$game" .gba)
settings=$room/home/Library/Preferences/melonDS
mkdir -p "$settings" "$room/card/_nds"
sync=false
if [ -z "${KEEP:-}" ]; then
    /bin/rm -f "$room/card.bin" "$room/card.bin.idx"
    sync=true
fi
if [ -e "$game" ]; then
    cp "$game" "$room/card/game.gba"
fi
/bin/rm -f "$room"/card/_nds/*.txt
cat >"$room/card/_nds/conchiglia-gba.ini" <<END
[CONCHIGLIA-GBA]
GBA_PATH = sd:/game.gba
${INI:-}
END
# It writes its settings again when it closes, so they are made anew.
cat >"$settings/melonDS.toml" <<END
[Emu]
DirectBoot = true
ExternalBIOSEnable = false
ConsoleType = 0
[JIT]
Enable = false
[DLDI]
Enable = true
FolderSync = $sync
FolderPath = "$room/card"
ImagePath = "$room/card.bin"
ImageSize = 1
ReadOnly = false
END
# It refuses to add its card driver if a label in the program says that the space is 16 KB,
# although its driver is smaller. The label is changed in a copy.
python3 - build/conchiglia-gba.nds "$room/program.nds" <<'END'
import sys
program = bytearray(open(sys.argv[1], "rb").read())
at = program.find(b"\xED\xA5\x8D\xBF Chishm\0")
program[at + 15] = 15
open(sys.argv[2], "wb").write(program)
END
# To a file, and not to a terminal, which loses a part when the computer is busy.
HOME=$room/home CFFIXED_USER_HOME=$room/home \
    "$melonds" "$room/program.nds" </dev/null >"$room/log.txt" 2>&1 &
emulator=$!
trap 'kill -9 $emulator 2>/dev/null' EXIT
passed=0
until grep -aqE '^@@ (END|CRASH|PANIC|LOADER: END)' "$room/log.txt" || [ "$passed" -ge $((seconds * 4)) ]; do
    sleep 0.25
    passed=$((passed + 1))
done
sleep "${AFTER:-0}"
# Not the pictures, which are long: see tests/pictures.py.
grep -a '@@' "$room/log.txt" | grep -avE '^@@ [PS] ' || echo "The program printed nothing"
grep -aqE '^@@ (LOADER: )?END' "$room/log.txt" || { echo "Not finished after $seconds s"; exit 1; }
! grep -aqE '@@ (FAIL|CRASH|PANIC)' "$room/log.txt"
