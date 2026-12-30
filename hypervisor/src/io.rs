//! The registers of the GBA. Those for the picture are nearly the same on the DS, and go
//! straight there. The others are answered here.

use crate::hardware::{KEYCNT, KEYINPUT, read16, write16};
use crate::{Global, audio, calls, dma, irq, timers, video};
use gba_core::ipc::keys_for_game;

/// What the game wrote last, also where it cannot read it.
#[unsafe(link_section = ".dtcm")]
static WRITTEN: Global<[u16; 0x100]> = Global::new([0; 0x100]);
static WAITS: Global<u16> = Global::new(0);

const REGISTERS: usize = 0x0400_0000;
/// Of these, some bits start something, and are not kept.
const STARTS: [(usize, u16); 5] = [
    (0x64, 1 << 15),
    (0x6C, 1 << 15),
    (0x74, 1 << 15),
    (0x7C, 1 << 15),
    (0x82, 1 << 15 | 1 << 11),
];

/// `at` is one of the registers, without the address of the first.
#[inline(always)]
pub fn written(at: usize) -> u16 {
    WRITTEN.get()[(at / 2) & 0xFF]
}

#[inline(always)]
pub fn keep(at: usize, value: u16) {
    WRITTEN.get()[(at / 2) & 0xFF] = value;
}

pub fn written32(at: usize) -> u32 {
    u32::from(written(at)) | u32::from(written(at + 2)) << 16
}

/// All as the BIOS leaves it.
pub fn reset() {
    for (at, len) in [
        (0x0500_0000, 0x400),
        (0x0600_0000, 0x1_8000),
        (0x0700_0000, 0x400),
    ] {
        calls::clear_memory(at, len);
    }
    clear(true, true, true);
    *WAITS.get() = 0;
}

/// Clears the registers for the cable, for the sound, and all others. The picture is empty
/// afterwards, in any case.
pub fn clear(cable: bool, sound: bool, others: bool) {
    write(0, 0x80);
    if cable {
        (0x120..0x130).step_by(2).for_each(|at| keep(at, 0));
        keep(0x134, 0x8000);
        write(0x132, 0);
    }
    if sound {
        (0x60..0xA0).step_by(2).for_each(|at| keep(at, 0));
        audio::reset();
        keep(0x88, 0x200);
    }
    if others {
        for channel in 0..4 {
            write(0xBA + channel * 12, 0);
            write(0x102 + channel * 4, 0);
        }
        (4..0x56).step_by(2).for_each(|at| write(at, 0));
        (0xB0..0x110).step_by(2).for_each(|at| keep(at, 0));
        for at in [0x20, 0x26, 0x30, 0x36] {
            write(at, 0x100);
        }
        irq::reset();
    }
}

#[inline(always)]
pub fn read(at: u32) -> u16 {
    let at = at as usize & 0xFF_FFFE;
    match at {
        4 => video::status(),
        6 => video::line(),
        0x84 => audio::status(),
        0x100..0x110 => timers::read(at - 0x100),
        0x130 => keys_for_game(read16(KEYINPUT), video::other_keys()),
        0..0x200 => written(at),
        0x200 | 0x202 | 0x208 => irq::read(at as u32),
        0x204 => *WAITS.get(),
        0x300 => 1,
        _ => 0,
    }
}

#[inline(always)]
pub fn write(at: u32, value: u16) {
    #[cfg(any(feature = "trace", feature = "measure"))]
    if crate::trace::log(at, value) {
        return;
    }
    let at = at as usize & 0xFF_FFFE;
    if at < 0x200 {
        keep(at, value);
    }
    match at {
        0 => video::set_control(value),
        4 => video::set_status(value),
        8..0x10 => video::set_layer((at - 8) / 2, value),
        0x20..0x30 => video::set_affine(),
        0x10..0x20 | 0x30..0x4E | 0x50..0x56 => write16(REGISTERS + at, value),
        0xA0..0xA8 => audio::push(at >> 2 & 1, value.into(), 2),
        0x60..0xA0 => audio::write(at, value),
        0xB0..0xE0 => {
            if at % 12 == 0xBA % 12 {
                dma::control((at - 0xBA) / 12, value);
            }
        }
        0x100..0x110 => timers::write(at - 0x100, value),
        0x128 => serial(value),
        0x132 => {
            write16(KEYCNT, value);
            irq::choose();
        }
        0x200 | 0x202 | 0x208 => irq::write(at as u32, value),
        0x204 => *WAITS.get() = value,
        _ => {}
    }
    if let Some((at, starts)) = STARTS.iter().find(|(start, _)| *start == at) {
        keep(*at, value & !starts);
    }
}

#[inline(always)]
pub fn write32(at: u32, value: u32) {
    if at & 0xFF_FFF8 == 0xA0 {
        audio::push(at as usize >> 2 & 1, value, 4);
        return;
    }
    write(at, value as u16);
    write(at + 2, (value >> 16) as u16);
}

pub fn write8(at: u32, value: u8) {
    #[cfg(any(feature = "trace", feature = "measure"))]
    if crate::trace::log8(at, value) {
        return;
    }
    let shift = (at & 1) * 8;
    let half = u16::from(value) << shift;
    match at & 0xFF_FFFF {
        // These forget what is written with ones.
        0x202 | 0x203 => irq::write(0x202, half),
        // The processor stops until there is something to do.
        0x301 => irq::wait(),
        _ => {
            let others = read_back(at & !1) & !(0xFF << shift);
            write(at & !1, others | half);
        }
    }
}

/// What the other half of a register holds.
fn read_back(at: u32) -> u16 {
    match at & 0xFF_FFFF {
        at @ 0..0x200 => written(at as usize),
        _ => read(at),
    }
}

/// Nobody is at the other end of the cable.
fn serial(value: u16) {
    const START: u16 = 1 << 7;
    let is_multiplayer = value >> 12 & 3 == 2;
    let has_own_clock = value & 1 != 0;
    if value & START == 0 || !(is_multiplayer || has_own_clock) {
        return;
    }
    // What comes back is what a wire without anything on it says.
    for at in [0x120, 0x122, 0x124, 0x126] {
        keep(at, 0xFFFF);
    }
    keep(0x128, value & !START);
    if value & 1 << 14 != 0 {
        irq::raise(irq::SERIAL);
    }
}
