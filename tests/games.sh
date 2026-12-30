#!/bin/sh
# Builds the games in games/ into build/games.
set -eu
cd "$(dirname "$0")/.."
export DEVKITARM="${DEVKITARM:-${DEVKITPRO:-/opt/devkitpro}/devkitARM}"
export PATH="$DEVKITARM/bin:$PATH"
mkdir -p build/games

# Usage: game NAME [FEATURE]
game() {
    cargo build --release -p conchiglia-gba-games --target thumbv4t-none-eabi ${2:+--features "$2"} \
        -Z build-std=core -Z build-std-features=compiler-builtins-mem
    arm-none-eabi-ld -T games/game.ld --gc-sections --no-warn-rwx-segments \
        target/thumbv4t-none-eabi/release/libgba_games.a -o "build/games/$1.elf"
    arm-none-eabi-objcopy -O binary "build/games/$1.elf" "build/games/$1.gba"
}
game check
for name in forms long sram flash eeprom lost leave speed console; do
    game "$name" "$name"
done
arm-none-eabi-gcc -specs=gba.specs -mthumb -mthumb-interwork -mcpu=arm7tdmi -O2 -Wall \
    games/program.c -o build/games/program.elf
arm-none-eabi-objcopy -O binary build/games/program.elf build/games/program.gba
# The first copy of its functions is in the first 2 MB, the next one goes across the end of the
# part that stays in memory on a DSi, and the last one is where the longest games end. The middle
# one has its own helpers of the compiler, and the last one uses those at the beginning.
python3 games/far.py >build/games/functions.c
far() {
    arm-none-eabi-gcc -mthumb -mthumb-interwork -mcpu=arm7tdmi -Wall "$@"
}
far -O2 -DALL=near -c build/games/functions.c -o build/games/near.o &
far -Os -DALL=far -c build/games/functions.c -o build/games/last.o
arm-none-eabi-objcopy --redefine-sym far=middle build/games/last.o build/games/middle.o
far -r -nostdlib build/games/middle.o -lgcc -o build/games/middle-all.o
arm-none-eabi-objcopy --keep-global-symbol=middle --rename-section .text=.middle \
    build/games/middle-all.o build/games/middle.o
arm-none-eabi-objcopy --rename-section .text=.far build/games/last.o
wait
far -O2 -specs=gba.specs -DCOUNT="$(grep -c '^HERE' build/games/functions.c)" games/far.c \
    build/games/near.o build/games/middle.o build/games/last.o -o build/games/far.elf \
    -Wl,--section-start=.middle=0x08BE0000,--section-start=.far=0x09FA0000
arm-none-eabi-objcopy -O binary --change-section-lma .middle=0x08BE0000 \
    --change-section-lma .far=0x09FA0000 build/games/far.elf build/games/far.gba
# The report of `./build.sh measure` has this in its name.
printf TEST | dd of=build/games/console.gba bs=1 seek=172 conv=notrunc 2>/dev/null
# See games/src/long.rs.
python3 - build/games/long.gba <<'END'
import struct
import sys

with open(sys.argv[1], "r+b") as file:
    file.seek(0x10000)
    file.write(b"".join(
        struct.pack("<I", 0xE129F000 if at % 0x1000 == 0x800 else at // 4 * 0x9E3779B1 & 0xFFFFFFFF)
        for at in range(0x10000, 12 << 20, 4)))
END
ls -l build/games/*.gba
