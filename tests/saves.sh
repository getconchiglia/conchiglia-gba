#!/bin/sh
# What games keep has to reach the card: runs each of them twice on the same one.
set -eu
cd "$(dirname "$0")/.."
status=0
one() {
    /bin/rm -rf "build/emulator/$1/card"
    tests/emulator.sh "build/games/$1.gba" 30 && KEEP=1 tests/emulator.sh "build/games/$1.gba" 30
}
for name in sram flash eeprom; do
    one "$name" >"build/emulator-$name.txt" 2>&1 &
done
wait
for name in sram flash eeprom; do
    echo "== $name"
    grep "@@" "build/emulator-$name.txt" | grep -v LOADER || cat "build/emulator-$name.txt"
    grep -q '@@ ok kept' "build/emulator-$name.txt" || status=1
    ! grep -q FAIL "build/emulator-$name.txt" || status=1
done
exit $status
