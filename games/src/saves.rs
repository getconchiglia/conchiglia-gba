//! Keeps something in each kind of memory. The first time, all of it has to be empty. The
//! second time, on the same card, what the first one wrote has to be there.

use crate::checks::same;
use crate::gba::*;

/// What the libraries of games leave, by which the kind is known.
#[used]
#[unsafe(link_section = ".cartridge")]
#[unsafe(no_mangle)]
static KIND: Mark = Mark(*if cfg!(feature = "flash") {
    b"FLASH1M_V103"
} else if cfg!(feature = "eeprom") {
    b"EEPROM_V124\0"
} else {
    b"SRAM_V113\0\0\0"
});

/// Begins where a number would.
#[repr(align(4))]
struct Mark([u8; 12]);

const SRAM: u32 = 0x0E00_0000;
const EEPROM: u32 = 0x0DFF_FF00;
/// tests/saves.sh looks for it in the file.
const MARK: [u8; 8] = *b"KEPT IT!";

pub fn run() {
    let frames = count(0);
    read8(KIND.0.as_ptr() as u32);
    if cfg!(feature = "flash") {
        flash();
    } else if cfg!(feature = "eeprom") {
        eeprom();
    } else {
        sram();
    }
    settle();
    // The emulator keeps the last sector to itself until there is another, and the tests close
    // it before that.
    if cfg!(feature = "flash") {
        bank(0);
        command(0xA0);
        write8(SRAM + 0x7000, frames as u8);
    } else if cfg!(feature = "eeprom") {
        write_eight(0, [frames as u8; 8]);
    } else {
        write8(SRAM, frames as u8);
    }
    settle();
}

/// Several parts, of which none is on the card yet.
pub fn leave() {
    for part in 0..8 {
        for (i, byte) in MARK.into_iter().enumerate() {
            write8(SRAM + part * 0x1000 + i as u32, byte);
        }
    }
    crate::gba::leave();
}

/// The card is written when nothing has changed for a while.
fn settle() {
    for _ in 0..60 {
        wait_for_frame();
    }
}

/// Says which time this is, by what is there.
fn is_first(found: u64) -> bool {
    let is_first = found == u64::MAX;
    if is_first {
        say!("@@ ok empty");
    } else if found == u64::from_le_bytes(MARK) {
        say!("@@ ok kept");
    } else {
        say!("@@ FAIL found {found:016x}");
    }
    is_first
}

fn eight(at: u32) -> u64 {
    (0..8).fold(0, |sum, i| sum | u64::from(read8(at + i)) << (i * 8))
}

fn sram() {
    if is_first(eight(SRAM + 0x7FF0)) {
        for (i, byte) in MARK.into_iter().enumerate() {
            write8(SRAM + 0x7FF0 + i as u32, byte);
        }
    }
    same(
        "the memory repeats",
        read8(SRAM + 0xFFF0).into(),
        MARK[0].into(),
    );
}

fn command(value: u8) {
    write8(SRAM + 0x5555, 0xAA);
    write8(SRAM + 0x2AAA, 0x55);
    write8(SRAM + 0x5555, value);
}

fn bank(number: u8) {
    command(0xB0);
    write8(SRAM, number);
}

fn flash() {
    command(0x90);
    let name = read8(SRAM) as u32 | (read8(SRAM + 1) as u32) << 8;
    same("the name of the chip", name, 0x1362);
    command(0xF0);
    bank(1);
    if is_first(eight(SRAM + 0x3000)) {
        for (i, byte) in MARK.into_iter().enumerate() {
            command(0xA0);
            write8(SRAM + 0x3000 + i as u32, byte);
        }
    }
    bank(0);
    same("the other half", read8(SRAM + 0x3000).into(), 0xFF);
    // Erases a part.
    command(0xA0);
    write8(SRAM + 0x4000, 0x12);
    same("a byte", read8(SRAM + 0x4000).into(), 0x12);
    command(0x80);
    write8(SRAM + 0x5555, 0xAA);
    write8(SRAM + 0x2AAA, 0x55);
    write8(SRAM + 0x4000, 0x30);
    same("nothing", read8(SRAM + 0x4000).into(), 0xFF);
}

/// Games speak to this one with copies, a bit in each half word.
fn send(bits: &[u8]) {
    for (i, byte) in bits.iter().enumerate() {
        write16(room() + i as u32 * 2, (*byte).into());
    }
    copy(room(), EEPROM, 1 << 31 | bits.len() as u32);
}

fn address(bits: &mut [u8], number: u32) {
    for i in 0..14 {
        bits[2 + i] = (number >> (13 - i) & 1) as u8;
    }
}

fn read_eight(number: u32) -> u64 {
    let mut bits = [1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    address(&mut bits, number);
    send(&bits);
    let answer = room() + 0x100;
    copy(EEPROM, answer, 1 << 31 | 68);
    let bit = |i: u32| u64::from(read16(answer + i * 2) & 1);
    (4..68).fold(0, |sum, i| sum << 1 | bit(i)).swap_bytes()
}

fn write_eight(number: u32, bytes: [u8; 8]) {
    let mut bits = [0; 81];
    bits[0] = 1;
    address(&mut bits, number);
    for i in 0..64 {
        bits[16 + i] = bytes[i / 8] >> (7 - i % 8) & 1;
    }
    send(&bits);
}

fn eeprom() {
    const NUMBER: u32 = 700;
    if is_first(read_eight(NUMBER)) {
        write_eight(NUMBER, MARK);
        same("it is done", (read16(EEPROM) & 1).into(), 1);
        let kept = read_eight(NUMBER);
        same("eight bytes", kept as u32, u64::from_le_bytes(MARK) as u32);
    }
}
