#!/bin/sh
# Runs all games in the simulator, with the memory of a DS and with that of a DSi. Needs
# `./build.sh trace` and tests/games.sh.
set -eu
cd "$(dirname "$0")/.."
cargo build --release -p conchiglia-gba-simulator
mkdir -p build/simulator
/bin/rm -f build/simulator/*
for game in check forms long far program sram flash eeprom; do
    for console in "" --dsi; do
        out=build/simulator/$game$console
        {
            target/release/conchiglia-gba-simulator build/hypervisor.bin "build/games/$game.gba" \
                --seconds 60 $console >"$out.txt" 2>&1 && touch "$out.good"
        } &
    done
done
# The buttons that leave a game work while it is busy, those for the size change it, also on the
# lower screen, and a game that runs away says so.
target/release/conchiglia-gba-simulator build/hypervisor.bin build/games/program.gba \
    --seconds 10 --leave >build/simulator/leaving.txt 2>&1 && touch build/simulator/leaving.good &
target/release/conchiglia-gba-simulator build/hypervisor.bin build/games/check.gba \
    --seconds 60 --keys --bottom >build/simulator/keys.txt 2>&1 && touch build/simulator/keys.good &
target/release/conchiglia-gba-simulator build/hypervisor.bin build/games/lost.gba \
    --seconds 10 >build/simulator/lost.txt 2>&1 || {
    ! grep -q '@@ CRASH The game got lost' build/simulator/lost.txt || touch build/simulator/lost.good
}
wait
status=0
for out in build/simulator/*.txt; do
    if [ -e "${out%.txt}.good" ]; then
        echo "good: $(basename "$out" .txt), $(grep -c '^@@ ok' "$out" || true) checks"
    else
        echo "NOT good: $(basename "$out" .txt)"
        grep -v '^@@ ok' "$out"
        status=1
    fi
done
exit $status
