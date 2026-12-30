//! What is used of the system library, calico, and of the registers.

use core::arch::asm;
use core::ffi::c_void;
use core::ptr::{read_volatile, write_volatile};

/// The first channel for messages that the system library leaves to programs.
pub const CHANNEL: u32 = 23;
const IRQ_VBLANK: u32 = 1;
const KEYS: *const u16 = 0x0400_0130 as *const u16;
/// How many ticks of the system library there are in a second.
pub const TICKS: u32 = 33_513_982 / 64;

unsafe extern "C" {
    static g_isTwlMode: bool;

    pub fn tickInit();
    fn tickGetCount() -> u64;
    pub fn blkInit();
    pub fn blkDevIsPresent(device: u32) -> bool;
    pub fn blkDevInit(device: u32) -> bool;
    pub fn blkDevReadSectors(device: u32, into: *mut c_void, first: u32, count: u32) -> bool;
    pub fn blkDevWriteSectors(device: u32, from: *const c_void, first: u32, count: u32) -> bool;
    pub fn pxiWaitRemote(channel: u32);
    fn pxiSendPacket(packet: u32);
    fn threadIrqWait(is_next: bool, mask: u32) -> u32;
    fn armDCacheFlushAll();
    fn armDCacheInvalidate(at: *const c_void, len: usize);
}

pub fn is_dsi() -> bool {
    // SAFETY: set before the program starts.
    unsafe { g_isTwlMode }
}

pub fn ticks() -> u32 {
    // SAFETY: `main` has started the clock.
    unsafe { tickGetCount() as u32 }
}

pub fn send(channel: u32) {
    // SAFETY: a message that is nothing but its channel.
    unsafe { pxiSendPacket(channel) }
}

pub fn wait_for_frame() {
    // SAFETY: the system library turns this interrupt on when it starts.
    unsafe { threadIrqWait(true, IRQ_VBLANK) };
}

/// Until none is pressed, and then one is.
pub fn wait_for_button() {
    for is_pressed in [false, true] {
        // SAFETY: a register. A bit is zero while its button is pressed.
        while (unsafe { read_volatile(KEYS) } & 0x3FF != 0x3FF) != is_pressed {
            wait_for_frame();
        }
    }
}

/// Everything that was written reaches the memory.
pub fn flush() {
    // SAFETY: has no other effect.
    unsafe { armDCacheFlushAll() }
}

/// The next reads come from the memory.
pub fn forget(at: *const c_void, len: usize) {
    // SAFETY: only for what this processor does not write.
    unsafe { armDCacheInvalidate(at, len) }
}

/// Leaves this program for the one at this address.
pub fn hand_over(at: usize) -> ! {
    // SAFETY: nothing of this program is used again. With the caches and the protection of the
    // memory off, the hypervisor finds the processor as after a reset.
    unsafe {
        write_volatile(0x0400_0208 as *mut u32, 0);
        write_volatile(0x0400_0210 as *mut u32, 0);
        armDCacheFlushAll();
        asm!(
            "mrs r1, cpsr",
            "orr r1, r1, #0xC0",
            "msr cpsr_c, r1",
            "mov r1, #0",
            "mcr p15, 0, r1, c7, c10, 4",
            "ldr r1, =0x00002078",
            "mcr p15, 0, r1, c1, c0, 0",
            "mov r1, #0",
            "mcr p15, 0, r1, c7, c5, 0",
            "mcr p15, 0, r1, c7, c6, 0",
            "bx r0",
            in("r0") at,
            options(noreturn),
        )
    }
}

/// Emulators print this. On the console nothing happens.
#[cfg(feature = "trace")]
pub fn print(text: &str) {
    static mut LINE: [u8; 512] = [0; 512];
    let len = text.len().min(500);
    // SAFETY: only this function uses the line. The address is that of nothing.
    unsafe {
        let line = &mut *core::ptr::addr_of_mut!(LINE);
        line[..len].copy_from_slice(&text.as_bytes()[..len]);
        line[len..len + 2].copy_from_slice(b"\n\0");
        armDCacheFlushAll();
        write_volatile(0x04FF_FA10 as *mut u32, line.as_ptr() as u32);
    }
}

/// The same for a step of this program.
pub fn log(text: &str) {
    #[cfg(feature = "trace")]
    {
        use core::fmt::Write;
        let mut line = crate::Text::<300>::new();
        let _ = write!(line, "@@ LOADER: {text}");
        print(line.get());
        // An emulator that writes to a file keeps the last part until there is more.
        if text == "END" {
            (0..1024).for_each(|_| {
                print("................................................................")
            });
        }
    }
    let _ = text;
}
