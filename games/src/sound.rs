//! Sounds, each of which tests/sounds.py measures.

use crate::gba::*;

const IO: u32 = 0x0400_0000;

/// Half a period of 32 samples.
const SINE: [u8; 16] = [
    0, 20, 38, 56, 71, 83, 92, 98, 100, 98, 92, 83, 71, 56, 38, 20,
];

pub fn run() {
    write16(IO + 0x84, 0x80);
    write16(IO + 0x88, 0x200);
    recorded();
    voices();
    write16(IO + 0x84, 0);
}

/// 512 periods in a second, 16384 samples.
fn recorded() {
    let from = room();
    for i in 0..ROOM_LEN {
        let value = SINE[i as usize % 16];
        let value = if i % 32 < 16 {
            value
        } else {
            value.wrapping_neg()
        };
        write8(from + i, value);
    }
    let interruptions = count(9);
    write16(IO + 0x200, 1 | 1 << 9);
    write16(IO + 0x82, 0x0B04);
    write32(IO + 0xBC, from);
    write32(IO + 0xC0, IO + 0xA0);
    write16(IO + 0xC6, 0xB640 | 1 << 14);
    write16(IO + 0x100, 0u16.wrapping_sub(1024));
    write16(IO + 0x102, 0x80);
    for _ in 0..10 {
        wait_for_frame();
    }
    keep_sound(0);
    let interruptions = count(9) - interruptions;
    say!("@@ interruptions {interruptions}");
    write16(IO + 0xC6, 0);
    write16(IO + 0x200, 1);
    for _ in 0..10 {
        wait_for_frame();
    }
    // Nothing is left.
    keep_sound(1);
    write16(IO + 0x102, 0);
}

fn voices() {
    write16(IO + 0x82, 2);
    // A square wave: 440 periods in a second.
    write16(IO + 0x80, 0x1177);
    write16(IO + 0x60, 0);
    write16(IO + 0x62, 0xF080);
    write16(IO + 0x64, 0x8000 | (2048 - 131_072_u32 / 440) as u16);
    wait_for_frame();
    keep_sound(2);

    // The one with a wave of its own, here a ramp: 220 periods in a second.
    write16(IO + 0x80, 0x4477);
    write16(IO + 0x70, 0x40);
    for i in 0..8 {
        // Two samples in each byte, the first in its upper half.
        let two = |i: u16| (i & 15) << 4 | (i + 1) & 15;
        write16(
            IO + 0x90 + i * 2,
            two(i as u16 * 4) | two(i as u16 * 4 + 2) << 8,
        );
    }
    write16(IO + 0x70, 0x80);
    write16(IO + 0x72, 0x2000);
    write16(IO + 0x74, 0x8000 | (2048 - 65_536_u32 / 220) as u16);
    wait_for_frame();
    keep_sound(3);

    // Noise, that gets quieter.
    write16(IO + 0x80, 0x8877);
    write16(IO + 0x78, 0xF200);
    write16(IO + 0x7C, 0x8000 | 0x12);
    wait_for_frame();
    keep_sound(4);
}
