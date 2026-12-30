//! What is used of the system library, calico, and of the registers.

use core::ffi::c_void;
use core::ptr::{read_volatile, write_volatile};

pub const DISPSTAT: usize = 0x0400_0004;
pub const PXI_SYNC: usize = 0x0400_0180;
const IME: usize = 0x0400_0208;
const IE: usize = 0x0400_0210;

pub const IRQ_VBLANK: u32 = 1;
pub const IRQ_PXI_SYNC: u32 = 1 << 16;
/// The first channel for messages that the system library leaves to programs.
pub const CHANNEL: u32 = 23;
pub const RTC_DATE_TIME: u32 = 2;

unsafe extern "C" {
    static g_isTwlMode: bool;

    pub fn envReadNvramSettings();
    pub fn rtcInit();
    pub fn rtcReadRegister(register: u32, into: *mut c_void, len: usize);
    pub fn pmInit();
    pub fn pmShouldReset() -> bool;
    pub fn pmSoundSetAmpPower(is_on: bool);
    pub fn svcSoundBias(is_on: bool, delay: u32);
    pub fn pmicReadRegister(register: u32) -> u8;
    pub fn pmicWriteRegister(register: u32, value: u8) -> bool;
    pub fn pmicIssueShutdown() -> !;
    pub fn mcuIssueReset() -> !;
    pub fn mutexLock(mutex: *mut c_void);
    pub fn mutexUnlock(mutex: *mut c_void);
    pub static mut g_spiMutex: [u32; 0];
    pub fn blkInit();
    pub fn blkDevReadSectors(device: u32, into: *mut c_void, first: u32, count: u32) -> bool;
    pub fn blkDevWriteSectors(device: u32, from: *const c_void, first: u32, count: u32) -> bool;
    pub fn pxiSetHandler(channel: u32, call: extern "C" fn(*mut c_void, u32), user: *mut c_void);
    pub fn irqSet(mask: u32, call: extern "C" fn());
    pub fn threadIrqWait(is_next: bool, mask: u32) -> u32;
}

pub fn is_dsi() -> bool {
    // SAFETY: set before the program starts.
    unsafe { g_isTwlMode }
}

/// # Safety
/// `at` has to be a register.
pub unsafe fn write16(at: usize, value: u16) {
    unsafe { write_volatile(at as *mut u16, value) }
}

/// # Safety
/// `at` has to be a register.
pub unsafe fn write32(at: usize, value: u32) {
    unsafe { write_volatile(at as *mut u32, value) }
}

/// # Safety
/// `at` has to be a register.
pub unsafe fn read16(at: usize) -> u16 {
    unsafe { read_volatile(at as *const u16) }
}

/// # Safety
/// `at` has to be a register.
pub unsafe fn read32(at: usize) -> u32 {
    unsafe { read_volatile(at as *const u32) }
}

/// # Safety
/// There has to be something that answers to these interrupts.
pub unsafe fn irq_enable(mask: u32) {
    unsafe {
        let before = read32(IME);
        write32(IME, 0);
        write32(IE, read32(IE) | mask);
        write32(IME, before);
    }
}
