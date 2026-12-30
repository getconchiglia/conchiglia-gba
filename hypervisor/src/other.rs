//! Speaks with the ARM7, through the memory described in `gba_core::ipc`.

use crate::hardware::{self, PXI_SYNC, drain_writes, forget, write16};
use crate::measure;
use core::ptr::{addr_of, addr_of_mut, read_volatile, write_volatile};
use core::slice::from_raw_parts_mut;
use gba_core::ipc::{From7, From9, ORDERS, RING, SAVE_MAX, SECTOR, SHARED, Shared};

const SHARED_MEMORY: *mut Shared = SHARED as *mut Shared;

#[inline(always)]
fn from9() -> *mut From9 {
    // SAFETY: only an address.
    unsafe { addr_of_mut!((*SHARED_MEMORY).from9) }
}

/// Reads what the ARM7 has written.
#[inline(always)]
fn ask<T: Copy>(field: impl FnOnce(*const From7) -> *const T) -> T {
    // SAFETY: the whole of it belongs to the ARM7, so nothing of ours is forgotten.
    unsafe {
        let from7 = addr_of!((*SHARED_MEMORY).from7);
        forget(from7 as usize, size_of::<From7>());
        read_volatile(field(from7))
    }
}

/// Tells the ARM7 to look.
#[inline(always)]
pub fn call() {
    drain_writes();
    write16(PXI_SYNC, 1 << 13);
}

/// Something to do for the sound. It is done after [`call`].
#[inline(always)]
pub fn order(order: u32) {
    // SAFETY: only this processor writes there, and never during an interruption of itself.
    unsafe {
        let ordered = addr_of_mut!((*from9()).ordered);
        let count = read_volatile(ordered);
        let place = addr_of_mut!((*from9()).orders[count as usize % ORDERS]);
        write_volatile(place, order);
        write_volatile(ordered, count.wrapping_add(1));
    }
}

/// Waits for sectors of the card.
pub fn read_card(sector: u32, count: u32, into: usize) -> bool {
    #[cfg(feature = "measure")]
    return crate::measure::within(crate::measure::Kind::Card, || ask_card(sector, count, into));
    #[cfg(not(feature = "measure"))]
    ask_card(sector, count, into)
}

fn ask_card(sector: u32, count: u32, into: usize) -> bool {
    // SAFETY: only this function writes these, and it does not run twice at a time.
    unsafe {
        let from9 = from9();
        write_volatile(addr_of_mut!((*from9).disk_sector), sector);
        write_volatile(addr_of_mut!((*from9).disk_count), count);
        write_volatile(addr_of_mut!((*from9).disk_into), into as u32);
        let asked = read_volatile(addr_of!((*from9).disk_asked)).wrapping_add(1);
        write_volatile(addr_of_mut!((*from9).disk_asked), asked);
        call();
        while ask(|it| addr_of!((*it).disk_served)) != asked {}
        ask(|it| addr_of!((*it).disk_failed)) == 0
    }
}

/// X, Y and the lid.
pub fn keys() -> u32 {
    // SAFETY: only an address.
    ask(|it| unsafe { addr_of!((*it).keys) })
}

pub fn time() -> [u8; 7] {
    // SAFETY: only an address.
    let time = ask(|it| unsafe { addr_of!((*it).clock) });
    core::array::from_fn(|i| time[i])
}

/// One byte for each part of the save that has changed.
pub fn changed() -> &'static mut [u8] {
    // SAFETY: this processor only sets them, in a single place at a time.
    unsafe {
        let first = addr_of_mut!((*from9()).changed).cast();
        from_raw_parts_mut(first, SAVE_MAX / SECTOR)
    }
}

/// The samples that the ARM7 plays.
#[inline(always)]
pub fn ring(number: usize) -> *mut i8 {
    // SAFETY: only an address.
    unsafe {
        addr_of_mut!((*from9()).rings)
            .cast::<i8>()
            .add(number * RING)
    }
}

pub fn wave() -> *mut [i8; 64] {
    // SAFETY: only an address.
    unsafe { addr_of_mut!((*from9()).wave) }
}

pub fn metal() -> *mut [i8; gba_core::psg::METAL] {
    // SAFETY: only an address.
    unsafe { addr_of_mut!((*from9()).metal) }
}

/// There is a new report for the card.
#[cfg(feature = "measure")]
pub fn has_report() {
    // SAFETY: only this function writes it.
    unsafe {
        let report = addr_of_mut!((*from9()).report);
        write_volatile(report, read_volatile(report).wrapping_add(1));
    }
}

/// Asks the ARM7 to write the save and to restart the console.
pub fn leave() -> ! {
    measure!(report());
    // SAFETY: only this function writes it.
    unsafe { write_volatile(addr_of_mut!((*from9()).leave), 1) };
    call();
    loop {
        hardware::wait();
        hardware::write32(hardware::IF, u32::MAX);
        hardware::drain_messages();
    }
}
