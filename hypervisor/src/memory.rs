//! The memory of the GBA, as the game sees it.

use crate::entry::GAME;
use crate::hardware::{read8, read16, read32, write8, write16, write32};
use crate::{io, measure, rom, saves, video};
use core::ptr::addr_of;
use gba_core::cpu::{Bus, PC, THUMB, prefetched};

/// What a game reads from the BIOS, which only shows its last instruction.
const BIOS: u32 = 0xE129_F000;
const BIOS_LEN: u32 = 0x4000;
const PALETTE: usize = 0x0500_0000;
const SPRITES: usize = 0x0700_0000;

/// Reads and writes what the game may not reach by itself, and also the rest.
pub struct Memory;

/// Both small memories repeat.
#[inline(always)]
fn work(at: u32) -> usize {
    match at >> 24 {
        2 if at < 0x0204_0000 => at as usize,
        // The cartridge, where it really is.
        2 => at as usize,
        _ => 0x0300_0000 | at as usize & 0x7FFF,
    }
}

/// A place that can be written.
#[inline(always)]
fn work_to_write(at: u32) -> usize {
    match at >> 24 {
        2 => 0x0200_0000 | at as usize & 0x3_FFFF,
        _ => 0x0300_0000 | at as usize & 0x7FFF,
    }
}

/// What a game reads where there is nothing. Some look there for a list that they do not have,
/// and only find its end because this is not zero.
#[cold]
#[inline(never)]
fn nothing() -> u32 {
    // SAFETY: only reads two numbers. The first is still that of the instruction that reads.
    let (at, state) = unsafe {
        (
            addr_of!(GAME.r[PC]).read_volatile(),
            addr_of!(GAME.cpsr).read_volatile(),
        )
    };
    // As it is in the cartridge, and not as it has been changed to run here.
    prefetched(rom::original(at), state & THUMB != 0, |at| {
        if at >> 24 >= 8 {
            rom::read16(at)
        } else {
            read16(work(at))
        }
    })
}

impl Bus for Memory {
    #[unsafe(link_section = ".itcm")]
    #[inline(never)]
    fn read8(&mut self, at: u32) -> u32 {
        measure!(touch(at, false));
        match at >> 24 {
            8..=0xD => u32::from(rom::read16(at & !1)) >> ((at & 1) * 8) & 0xFF,
            4 => u32::from(io::read(at & !1)) >> ((at & 1) * 8) & 0xFF,
            2 | 3 => read8(work(at)).into(),
            5 => read8(PALETTE | at as usize & 0x3FF).into(),
            6 => read8(video::place(at)).into(),
            7 => read8(SPRITES | at as usize & 0x3FF).into(),
            0xE | 0xF => saves::read(at),
            0 if at < BIOS_LEN => BIOS >> ((at & 3) * 8) & 0xFF,
            _ => nothing() >> ((at & 3) * 8) & 0xFF,
        }
    }

    #[unsafe(link_section = ".itcm")]
    #[inline(never)]
    fn read16(&mut self, at: u32) -> u32 {
        measure!(touch(at, false));
        match at >> 24 {
            8..=0xD => rom::read16(at).into(),
            4 => io::read(at).into(),
            2 | 3 => read16(work(at)).into(),
            5 => read16(PALETTE | at as usize & 0x3FF).into(),
            6 => read16(video::place(at)).into(),
            7 => read16(SPRITES | at as usize & 0x3FF).into(),
            0xE | 0xF => saves::read(at) * 0x0101,
            0 if at < BIOS_LEN => BIOS >> ((at & 2) * 8) & 0xFFFF,
            _ => nothing() >> ((at & 2) * 8) & 0xFFFF,
        }
    }

    #[unsafe(link_section = ".itcm")]
    #[inline(never)]
    fn read32(&mut self, at: u32) -> u32 {
        measure!(touch(at, false));
        match at >> 24 {
            8..=0xD => rom::read32(at),
            4 => u32::from(io::read(at)) | u32::from(io::read(at + 2)) << 16,
            2 | 3 => read32(work(at)),
            5 => read32(PALETTE | at as usize & 0x3FF),
            6 => read32(video::place(at)),
            7 => read32(SPRITES | at as usize & 0x3FF),
            0xE | 0xF => saves::read(at) * 0x0101_0101,
            0 if at < BIOS_LEN => BIOS,
            _ => nothing(),
        }
    }

    #[unsafe(link_section = ".itcm")]
    #[inline(never)]
    fn write8(&mut self, at: u32, value: u32) {
        measure!(touch(at, true));
        match at >> 24 {
            4 => io::write8(at, value as u8),
            2 | 3 => write8(work_to_write(at), value as u8),
            // The video memory takes two bytes at a time: both are the same.
            5 => write16(
                PALETTE | at as usize & 0x3FE,
                (value & 0xFF) as u16 * 0x0101,
            ),
            6 if video::is_background(at) => {
                write16(video::place(at & !1), (value & 0xFF) as u16 * 0x0101);
            }
            0xE | 0xF => saves::write(at, value as u8),
            _ => {}
        }
    }

    #[unsafe(link_section = ".itcm")]
    #[inline(never)]
    fn write16(&mut self, at: u32, value: u32) {
        measure!(touch(at, true));
        match at >> 24 {
            4 => io::write(at, value as u16),
            2 | 3 => write16(work_to_write(at), value as u16),
            5 => write16(PALETTE | at as usize & 0x3FF, value as u16),
            6 => write16(video::place(at), value as u16),
            7 => write16(SPRITES | at as usize & 0x3FF, value as u16),
            8 => rom::write(at, value as u16),
            0xE | 0xF => saves::write(at, value as u8),
            _ => {}
        }
    }

    #[unsafe(link_section = ".itcm")]
    #[inline(never)]
    fn write32(&mut self, at: u32, value: u32) {
        measure!(touch(at, true));
        match at >> 24 {
            4 => io::write32(at, value),
            2 | 3 => write32(work_to_write(at), value),
            5 => write32(PALETTE | at as usize & 0x3FF, value),
            6 => write32(video::place(at), value),
            7 => write32(SPRITES | at as usize & 0x3FF, value),
            8 => {
                rom::write(at, value as u16);
                rom::write(at + 2, (value >> 16) as u16);
            }
            0xE | 0xF => saves::write(at, value as u8),
            _ => {}
        }
    }
}

/// Memory where every address is already the real one, and nothing special happens.
pub struct Plain;

impl Bus for Plain {
    #[inline(always)]
    fn read8(&mut self, at: u32) -> u32 {
        read8(at as usize).into()
    }
    #[inline(always)]
    fn read16(&mut self, at: u32) -> u32 {
        read16(at as usize).into()
    }
    #[inline(always)]
    fn read32(&mut self, at: u32) -> u32 {
        read32(at as usize)
    }
    #[inline(always)]
    fn write8(&mut self, at: u32, value: u32) {
        write8(at as usize, value as u8);
    }
    #[inline(always)]
    fn write16(&mut self, at: u32, value: u32) {
        write16(at as usize, value as u16);
    }
    #[inline(always)]
    fn write32(&mut self, at: u32, value: u32) {
        write32(at as usize, value);
    }
}

/// The same as [`Memory`], but asks first whether something is a plain part of the cartridge.
pub struct CartridgeFirst {
    pub was_plain: bool,
}

macro_rules! cartridge_first {
    ($read:ident) => {
        #[inline(always)]
        fn $read(&mut self, at: u32) -> u32 {
            if let Some(real) = rom::plain(at) {
                measure!(touch(at, false));
                Plain.$read(real)
            } else {
                self.was_plain = false;
                Memory.$read(at)
            }
        }
    };
}

impl Bus for CartridgeFirst {
    cartridge_first!(read8);
    cartridge_first!(read16);
    cartridge_first!(read32);
    fn write8(&mut self, at: u32, value: u32) {
        Memory.write8(at, value);
    }
    fn write16(&mut self, at: u32, value: u32) {
        Memory.write16(at, value);
    }
    fn write32(&mut self, at: u32, value: u32) {
        Memory.write32(at, value);
    }
}

/// For [`Plain`]: where up to `len` bytes that are only read begin, if they are in work memory
/// or in the part of the cartridge that is here.
pub fn plain_source(at: u32, len: usize) -> Option<u32> {
    match at >> 24 {
        2 if at < 0x0204_0000 => Some(at),
        3 => Some(work(at) as u32),
        8 | 9 => rom::plain_for(at, len),
        _ => None,
    }
}

/// For [`Plain`]: where `len` bytes that are written begin, if they are in one piece.
pub fn plain_target(at: u32, len: usize) -> Option<u32> {
    let (first, mut known) = span(at, true)?;
    while known < len {
        let (next, more) = span(at + known as u32, true)?;
        if next != first + known {
            return None;
        }
        known += more;
    }
    Some(first as u32)
}

/// Where the memory at `at` really is, and how many bytes follow it there. `None` for what can
/// only be reached a piece at a time.
pub fn span(at: u32, is_write: bool) -> Option<(usize, usize)> {
    let offset = at as usize;
    let within = |from: usize, len: usize| (from | offset & (len - 1), len - (offset & (len - 1)));
    Some(match at >> 24 {
        2 if at >= 0x0204_0000 && !is_write => return rom::span_here(offset),
        2 => within(0x0200_0000, 0x4_0000),
        3 => within(0x0300_0000, 0x8000),
        5 => within(PALETTE, 0x400),
        6 => (video::place(at), 0x4000 - (offset & 0x3FFF)),
        7 => within(SPRITES, 0x400),
        8..=0xD if !is_write => return rom::span(at),
        _ => return None,
    })
}

/// Whether there may be code.
pub fn is_work(at: u32) -> bool {
    matches!(at >> 24, 2 | 3)
}
