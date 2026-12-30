#!/bin/sh
# Builds build/conchiglia-gba.nds. Needs devkitPro with the nds-dev group.
# Usage: ./build.sh [FEATURES]. With `trace` it writes a log that emulators show, with `measure`
# it writes to the card where the time goes, and with `trace,measure` it does both.
set -eu
cd "$(dirname "$0")"
export DEVKITPRO="${DEVKITPRO:-/opt/devkitpro}"
export DEVKITARM="${DEVKITARM:-$DEVKITPRO/devkitARM}"
export PATH="$DEVKITARM/bin:$DEVKITPRO/tools/bin:$PATH"
features=${1:-}
calico=$DEVKITPRO/calico
mkdir -p build

# Usage: library NAME TARGET. Prints where the result is.
library() {
    cargo build --release -p "conchiglia-gba-$1" --target "$2" ${features:+--features "$features"} \
        -Z build-std=core -Z build-std-features=compiler-builtins-mem >&2
    echo "target/$2/release/libgba_$1.a"
}

# The hypervisor is a copy of memory inside the loader.
part=$(library hypervisor armv5te-none-eabi)
arm-none-eabi-ld -T hypervisor/hypervisor.ld --gc-sections --no-warn-rwx-segments \
    -Map build/hypervisor.map "$part" -o build/hypervisor.elf
arm-none-eabi-objcopy -O binary build/hypervisor.elf build/hypervisor.bin

# The system library puts its program for the ARM7 into memory that the game needs. It fits
# into the part that only this processor has, up to the driver of the flashcard.
sed -E 's/(wram +: ORIGIN = )0x37f8000, LENGTH = 0x17000/\10x3800000, LENGTH = 0xf000/' \
    "$calico/lib/ds7.ld" >build/arm7.ld
grep -q 'ORIGIN = 0x3800000, LENGTH = 0xf000' build/arm7.ld
sed 's|-dT ds7.ld|-dT build/arm7.ld|' "$calico/share/ds7.specs" >build/arm7.specs
grep -q 'build/arm7.ld' build/arm7.specs
part=$(library arm7 thumbv4t-none-eabi)
arm-none-eabi-gcc -specs=build/arm7.specs -march=armv4t -mthumb -L"$calico/lib" \
    -Wl,-Map,build/arm7.map "$part" -lcalico_ds7 -o build/arm7.elf

HYPERVISOR=$PWD/build/hypervisor.bin
export HYPERVISOR
part=$(library loader armv5te-none-eabi)
arm-none-eabi-gcc -specs="$calico/share/ds9.specs" -march=armv5te -L"$calico/lib" \
    -Wl,-Map,build/loader.map "$part" -lcalico_ds9 -o build/loader.elf

# Usage: end FILE SYMBOL LIMIT. Where a program ends must be before something else begins.
end() {
    at=$(arm-none-eabi-nm "$1" | awk -v name="$2" '$3 == name { print $1 }')
    [ -n "$at" ] && [ $((0x$at)) -le $(($3)) ] || {
        echo "$1 is too long: $2 is $at" >&2
        exit 1
    }
}
end build/loader.elf __heap_start_ntr 0x02040000
end build/loader.elf __heap_start_twl 0x02040000
end build/arm7.elf __wram_bss_end 0x0380B000

icon=assets/icon.bmp
[ -f "$icon" ] || icon=$calico/share/nds-icon.bmp
# Without a game code: with one, melonDS takes the program for a game, and gives it no card.
ndstool -c build/conchiglia-gba.nds -9 build/loader.elf -7 build/arm7.elf \
    -b "$icon" "Conchiglia GBA;GBA hypervisor;Conchiglia project" >/dev/null
ls -l build/conchiglia-gba.nds
