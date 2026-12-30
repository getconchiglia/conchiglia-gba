//! The buttons that only this processor sees, the lights of the screens, and the way out.

use crate::{ffi, shared, tell};
use core::ptr::{addr_of, addr_of_mut, copy_nonoverlapping, read_volatile};
use gba_core::{autoload, ipc};

const KEYS_OF_BOTH: usize = 0x0400_0130;
const KEYS: usize = 0x0400_0136;
/// Set while the console is closed.
const LID: u32 = 1 << 7;

/// In the first register of the power chip.
const LIGHT_BOTTOM: u8 = 1 << 2;
const LIGHT_TOP: u8 = 1 << 3;

/// Where the game is now.
static mut IS_BELOW: bool = false;

fn keys() -> u32 {
    // SAFETY: a register that can be read at any time.
    unsafe { ffi::read16(KEYS) }.into()
}

/// The game begins.
pub fn start() {
    // SAFETY: filled in by the loader, and nothing else uses it yet.
    unsafe { IS_BELOW = read_volatile(addr_of!((*shared()).boot.screen)) != 0 };
    watch();
}

fn set_lights(lights: u8) {
    // SAFETY: the threads of the system library use the same chip.
    unsafe {
        let mutex = addr_of_mut!(ffi::g_spiMutex).cast();
        ffi::mutexLock(mutex);
        let others = ffi::pmicReadRegister(0) & !(LIGHT_TOP | LIGHT_BOTTOM);
        ffi::pmicWriteRegister(0, others | lights);
        ffi::mutexUnlock(mutex);
    }
}

/// To be called for each frame. Only the screen with the game is lit, and neither while the
/// console is closed.
pub fn watch() {
    // As they never are, so that the first time sets them.
    static mut LIGHTS: u8 = 0xFF;
    let keys = keys();
    // SAFETY: a register that can be read at any time, and two variables of this function and of
    // the one that calls it first. No interruption uses them.
    let (is_below, before) = unsafe {
        IS_BELOW = ipc::is_below(IS_BELOW, ffi::read16(KEYS_OF_BOTH), keys);
        (IS_BELOW, LIGHTS)
    };
    let below = if is_below { ipc::BELOW } else { 0 };
    // SAFETY: only an address.
    tell(|to| unsafe { addr_of_mut!((*to).keys) }, keys | below);
    let lights = match is_below {
        _ if keys & LID != 0 => 0,
        true => LIGHT_BOTTOM,
        false => LIGHT_TOP,
    };
    if lights != before {
        set_lights(lights);
        // SAFETY: as above.
        unsafe { LIGHTS = lights };
    }
}

/// Restarts the console, which starts what the loader has asked for, or turns it off.
pub fn leave(has_game: bool) -> ! {
    // The screens would flash.
    set_lights(0);
    // SAFETY: nothing else runs from here on, and the ARM9 waits. What follows belongs to the
    // program that starts the next one.
    unsafe {
        if !ffi::is_dsi() {
            ffi::pmicIssueShutdown();
        }
        let boot = addr_of!((*shared()).boot);
        if has_game && read_volatile(addr_of!((*boot).has_quit)) != 0 {
            let to = autoload::AT as *mut u8;
            copy_nonoverlapping(addr_of!((*boot).quit).cast(), to, autoload::LEN);
        }
        ffi::mcuIssueReset()
    }
}
