//! Carries out the orders of the ARM9 for the sound.

use crate::{ffi, shared};
use core::ptr::{addr_of, read_volatile};
use gba_core::ipc::{ORDERS, RING, order};
use gba_core::psg::METAL;

const POWER: usize = 0x0400_0304;
const CONTROL: usize = 0x0400_0500;
const CHANNELS: usize = 0x0400_0400;

/// Samples of 8 bits that start again when they end.
const PLAY_SAMPLES: u16 = 1 << 15 | 1 << 11;

pub fn start() {
    // SAFETY: turns on the sound, as the system library does for its own server.
    unsafe {
        ffi::write16(POWER, ffi::read16(POWER) | 1);
        for channel in 0..16 {
            ffi::write32(CHANNELS + channel * 16, 0);
        }
        ffi::pmSoundSetAmpPower(true);
        ffi::svcSoundBias(true, 0x80);
        ffi::write16(CONTROL, 1 << 15 | 127);
        // The voices that are made of samples always play the same places.
        let from9 = addr_of!((*shared()).from9);
        for (channel, at, len) in [
            (4, addr_of!((*from9).wave) as u32, 64),
            (5, addr_of!((*from9).metal) as u32, METAL as u32),
        ] {
            let channel = CHANNELS + channel * 16;
            ffi::write32(channel + 4, at);
            ffi::write16(channel + 10, 0);
            ffi::write32(channel + 12, len / 4);
        }
    }
}

pub fn silence() {
    // SAFETY: the volume of everything.
    unsafe { ffi::write16(CONTROL, 0) }
}

/// From now on, the ARM9 tells when there is something to do.
pub fn listen() {
    // SAFETY: this interrupt belongs to the system library only while it starts.
    unsafe {
        ffi::irqSet(ffi::IRQ_PXI_SYNC, carry_out);
        ffi::write16(ffi::PXI_SYNC, ffi::read16(ffi::PXI_SYNC) | 1 << 14);
        ffi::irq_enable(ffi::IRQ_PXI_SYNC);
    }
}

extern "C" fn carry_out() {
    static mut DONE: u32 = 0;
    // SAFETY: only this interrupt uses the counter, and it does not interrupt itself. The
    // ARM9 writes an order before it counts it.
    unsafe {
        let from9 = addr_of!((*shared()).from9);
        let ordered = read_volatile(addr_of!((*from9).ordered));
        while DONE != ordered {
            let order = read_volatile(addr_of!((*from9).orders[DONE as usize % ORDERS]));
            carry_out_one((order >> 16) as usize, order as u16);
            DONE = DONE.wrapping_add(1);
        }
    }
}

/// # Safety
/// Only for orders from the ARM9, which knows the registers.
unsafe fn carry_out_one(at: usize, value: u16) {
    let ring = at & 1;
    // Each stream is on two channels, one for the left side and one for the right.
    let sides = [(ring, 0), (ring + 2, 127)].map(|(channel, side)| (CHANNELS + channel * 16, side));
    match (at & !1) as u32 {
        order::START => unsafe {
            let samples = addr_of!((*shared()).from9.rings[ring]);
            for (channel, _) in sides {
                ffi::write32(channel, 0);
                ffi::write32(channel + 4, samples as u32);
                ffi::write16(channel + 8, value.wrapping_neg());
                ffi::write16(channel + 10, 0);
                ffi::write32(channel + 12, RING as u32 / 4);
            }
            for (channel, side) in sides {
                ffi::write16(channel + 2, PLAY_SAMPLES | side);
            }
        },
        order::STOP => sides
            .iter()
            .for_each(|(channel, _)| unsafe { ffi::write16(channel + 2, 0) }),
        order::PACE => sides
            .iter()
            .for_each(|(channel, _)| unsafe { ffi::write16(channel + 8, value.wrapping_neg()) }),
        #[cfg(feature = "trace")]
        order::RECORD => unsafe {
            use gba_core::ipc::{RECORDING, RECORDING_LEN};
            // Once, with the pace of the second channel, which has to be free.
            ffi::write16(CHANNELS + 0x18, value.wrapping_neg());
            ffi::write16(0x0400_0508, 0);
            ffi::write32(0x0400_0510, RECORDING as u32);
            ffi::write16(0x0400_0514, (RECORDING_LEN / 2) as u16);
            ffi::write16(0x0400_0508, 1 << 7 | 1 << 2);
        },
        _ => unsafe { ffi::write16(0x0400_0000 + at, value) },
    }
}
