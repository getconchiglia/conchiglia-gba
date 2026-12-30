//! The part of Conchiglia GBA that runs on the ARM7.
//!
//! Only this processor reaches the sound, the card, the clock, some buttons and the power. It
//! starts together with the loader, which uses the card through it, and stays when the game
//! starts. From then on, the two only speak through the memory described in `gba_core::ipc`.

#![no_std]

mod card;
mod ffi;
mod power;
mod sound;

use core::ptr::{addr_of, addr_of_mut, read_volatile, write_volatile};
use ffi::IRQ_VBLANK;
use gba_core::ipc::{From7, SHARED, Shared};

/// The memory that both processors see.
pub fn shared() -> *mut Shared {
    SHARED as *mut Shared
}

fn tell(field: impl FnOnce(*mut From7) -> *mut u32, value: u32) {
    // SAFETY: only this processor writes here, and the other one only reads whole words.
    unsafe { write_volatile(field(addr_of_mut!((*shared()).from7)), value) }
}

/// The loader has prepared a game.
extern "C" fn begin(_: *mut core::ffi::c_void, _: u32) {
    // SAFETY: only this function writes it, and `main` only reads it.
    unsafe { write_volatile(addr_of_mut!(HAS_GAME), true) }
}

static mut HAS_GAME: bool = false;

#[unsafe(no_mangle)]
extern "C" fn main() -> i32 {
    // SAFETY: these are the servers of the system library, each started once, in the order that
    // it asks for.
    unsafe {
        ffi::envReadNvramSettings();
        ffi::write16(ffi::DISPSTAT, 1 << 3);
        ffi::irq_enable(IRQ_VBLANK);
        ffi::rtcInit();
        ffi::pmInit();
        ffi::blkInit();
        sound::start();
        ffi::pxiSetHandler(ffi::CHANNEL, begin, core::ptr::null_mut());
        while !read_volatile(addr_of!(HAS_GAME)) {
            ffi::threadIrqWait(true, IRQ_VBLANK);
            if ffi::pmShouldReset() {
                power::leave(false);
            }
        }
    }
    play()
}

/// Serves the game until it ends.
fn play() -> ! {
    let mut card = card::Card::new();
    let mut frame = 0_u32;
    read_clock();
    power::start();
    sound::listen();
    tell(|to| unsafe { addr_of_mut!((*to).is_ready) }, 1);
    loop {
        // SAFETY: waits for either of two interrupts that are on.
        let why = unsafe { ffi::threadIrqWait(false, IRQ_VBLANK | ffi::IRQ_PXI_SYNC) };
        card.serve();
        if why & IRQ_VBLANK == 0 {
            continue;
        }
        frame = frame.wrapping_add(1);
        power::watch();
        if frame.is_multiple_of(16) {
            read_clock();
        }
        card.keep_save();
        #[cfg(feature = "measure")]
        card.keep_report();
        // SAFETY: the other processor only writes whole words there.
        let wants_to_leave = unsafe { read_volatile(addr_of!((*shared()).from9.leave)) } != 0;
        // SAFETY: only reads the state of the power button.
        if wants_to_leave || unsafe { ffi::pmShouldReset() } {
            sound::silence();
            card.finish();
            #[cfg(feature = "measure")]
            while card.keep_report() {}
            power::leave(true);
        }
    }
}

fn read_clock() {
    let mut time = [0_u8; 8];
    // SAFETY: the date and the time are seven bytes. Only this processor writes the copy, which
    // changes at most once each second, and which games read twice.
    unsafe {
        ffi::rtcReadRegister(ffi::RTC_DATE_TIME, time.as_mut_ptr().cast(), 7);
        // The hours have a bit for the afternoon.
        time[4] &= 0x3F;
        let to = addr_of_mut!((*shared()).from7.clock);
        if read_volatile(to) != time {
            write_volatile(to, time);
        }
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {
        // SAFETY: waits.
        unsafe { ffi::threadIrqWait(true, IRQ_VBLANK) };
    }
}
