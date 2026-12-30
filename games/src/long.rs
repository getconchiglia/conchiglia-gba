//! A game that is longer than the memory: tests/games.sh fills it with numbers that follow from
//! their addresses. Some of them look like instructions, which nobody may change.

use crate::checks::same;
use crate::gba::*;

const ROM: u32 = 0x0800_0000;
const FROM: u32 = 0x1_0000;
const LEN: u32 = 12 << 20;

fn wanted(offset: u32) -> u32 {
    // The same as in tests/games.sh.
    if offset % 0x1000 == 0x800 {
        0xE129_F000
    } else {
        (offset / 4).wrapping_mul(0x9E37_79B1)
    }
}

pub fn run() {
    // From one end to the other, and then all over the place.
    let mut wrong = 0;
    let mut offset = FROM;
    while offset < LEN {
        wrong += u32::from(read32(ROM + offset) != wanted(offset));
        offset += 0x1E84;
    }
    same("from one end to the other", wrong, 0);
    let mut random = 1_u32;
    let mut next = || {
        random = random.wrapping_mul(1_103_515_245).wrapping_add(12345);
        FROM + (random >> 4) % (LEN - FROM - 0x4000) / 4 * 4
    };
    let mut wrong = 0;
    for _ in 0..600 {
        let offset = next();
        wrong += u32::from(read32(ROM + offset) != wanted(offset));
        let half = read16(ROM + offset + 2);
        wrong += u32::from(u32::from(half) != wanted(offset) >> 16);
    }
    same("all over the place", wrong, 0);
    // Copies that cross from one piece to the next.
    let mut wrong = 0;
    for _ in 0..20 {
        let offset = next();
        copy(ROM + offset, room(), 1 << 31 | 1 << 26 | 0x1000);
        for i in (0..0x4000).step_by(0x204) {
            wrong += u32::from(read32(room() + i) != wanted(offset + i));
        }
    }
    same("long copies", wrong, 0);
    // The same place through the other two windows.
    let offset = 0x50_0004;
    same(
        "another window",
        read32(0x0A00_0000 + offset),
        wanted(offset),
    );
    same(
        "the last window",
        read32(0x0C00_0000 + offset),
        wanted(offset),
    );
    let frames = count(0);
    wait_for_frame();
    same("time goes on", u32::from(count(0) > frames), 1);
    sound_from_the_card();
}

/// Nothing but the sound asks for these parts of the game, in the middle of anything.
fn sound_from_the_card() {
    const IO: u32 = 0x0400_0000;
    write16(IO + 0x84, 0x80);
    write16(IO + 0x82, 0x0B04);
    write16(IO + 0x100, 0u16.wrapping_sub(256));
    write16(IO + 0x102, 0x80);
    write32(IO + 0xBC, ROM + 0x60_0000);
    write32(IO + 0xC0, IO + 0xA0);
    write32(IO + 0xC4, 0xB600_0004);
    let before = count(0);
    let (mut sum, mut again) = (0, 0);
    let work = || {
        (0..20_000_u32).fold(1_u32, |sum, i| {
            sum.rotate_left(5) ^ core::hint::black_box(i).wrapping_mul(0x9E37_79B1)
        })
    };
    let right = work();
    while count(0) - before < 60 {
        sum += u32::from(work() != right);
        again += 1;
    }
    write32(IO + 0xC4, 0);
    write16(IO + 0x102, 0);
    same("a sound from the card disturbs nothing", sum, 0);
    same("and there was time for more", u32::from(again > 1), 1);
}
