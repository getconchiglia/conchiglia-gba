//! The memory with the progress of the game. The ARM7 writes what changes to the card.

use crate::{Global, boot, other};
use core::slice::{from_raw_parts, from_raw_parts_mut};
use gba_core::ipc::SAVE;
use gba_core::save::{Chip, Kind};

static CHIP: Global<Chip> = Global::new(Chip::new(Kind::Sram, 32 * 1024));

pub fn start() {
    *CHIP.get() = Chip::new(Kind::from_number(boot().save_kind), boot().save_len);
}

fn content() -> &'static [u8] {
    // SAFETY: the loader has made it this long, and only this module writes there.
    unsafe { from_raw_parts(SAVE as *const u8, CHIP.get().len as usize) }
}

fn content_to_write() -> &'static mut [u8] {
    // SAFETY: as above.
    unsafe { from_raw_parts_mut(SAVE as *mut u8, CHIP.get().len as usize) }
}

/// Whether there is an EEPROM at this address. The longest games leave it little room.
#[inline(always)]
pub fn is_eeprom(at: u32) -> bool {
    at >> 24 == 0xD
        && CHIP.get().kind == Kind::Eeprom
        && (boot().rom_len <= 0x100_0000 || at >= 0x0DFF_FF00)
}

pub fn read(at: u32) -> u32 {
    CHIP.get().read(content(), at)
}

pub fn write(at: u32, value: u8) {
    CHIP.get()
        .write(content_to_write(), other::changed(), at, value);
}

/// The game sends this many bits to an EEPROM.
pub fn send(count: u32, next: impl FnMut() -> u32) {
    CHIP.get()
        .send(content_to_write(), other::changed(), count, next);
}

/// The bit with this number of its answer.
pub fn receive(number: u32) -> u32 {
    CHIP.get().receive(content(), number)
}
