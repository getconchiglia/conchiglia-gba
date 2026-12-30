//! The registers and the memory of the GBA.

use core::arch::asm;
use core::fmt::{Arguments, Write};
use core::ptr::{addr_of, addr_of_mut, read_volatile, write_volatile};

/// One instruction each, which reads into another register than the one with the address, and
/// does not change that. melonDS gets the others wrong where the processor stops: a real ARM9
/// puts the address back, as [`crate::forms`] checks.
macro_rules! access {
    ($read:ident, $write:ident, $type:ty, $load:literal, $store:literal) => {
        pub fn $read(at: u32) -> $type {
            let value: u32;
            // SAFETY: only for places that exist.
            unsafe {
                asm!(concat!($load, " {}, [{}]"), out(reg) value, in(reg) at, options(nostack));
            }
            value as $type
        }
        pub fn $write(at: u32, value: $type) {
            // SAFETY: as above.
            unsafe {
                asm!(concat!($store, " {}, [{}]"), in(reg) u32::from(value), in(reg) at,
                    options(nostack));
            }
        }
    };
}
access!(read8, write8, u8, "ldrb", "strb");
access!(read16, write16, u16, "ldrh", "strh");
access!(read32, write32, u32, "ldr", "str");

/// Calls a function of the BIOS.
#[macro_export]
macro_rules! call {
    ($number:literal, $a:expr, $b:expr, $c:expr, $d:expr) => {{
        let (mut a, mut b, mut c, mut d) = ($a as u32, $b as u32, $c as u32, $d as u32);
        #[allow(unused_unsafe)]
        // SAFETY: the BIOS keeps the other registers.
        unsafe {
            core::arch::asm!(
                concat!("swi ", $number),
                inout("r0") a, inout("r1") b, inout("r2") c, inout("r3") d,
            );
        }
        let _ = (&mut a, &mut b, &mut c, &mut d);
        [a, b, c, d]
    }};
}

/// Emulators such as mGBA print what is written here.
const LOG: u32 = 0x04FF_F600;
const LOG_SEND: u32 = 0x04FF_F700;
const LOG_OPEN: u32 = 0x04FF_F780;
/// Only known to the hypervisor: writes the picture on the screen to the log.
const LOG_PICTURE: u32 = 0x04FF_F7F0;

/// The same with what is heard in the next quarter of a second.
const LOG_SOUND: u32 = 0x04FF_F7F4;
/// The same with the whole screen, which stays dark afterwards.
const LOG_SIZES: u32 = 0x04FF_F7F8;

const LOG_LEAVE: u32 = 0x04FF_F7F6;

pub fn open_log() {
    write16(LOG_OPEN, 0xC0DE);
}

struct Log(u32);

impl Write for Log {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        for byte in text.bytes() {
            if self.0 < 255 {
                write8(LOG + self.0, byte);
                self.0 += 1;
            }
        }
        Ok(())
    }
}

/// Whether anything has gone wrong.
static mut HAS_FAILED: bool = false;

pub fn fail() {
    // SAFETY: a whole byte.
    unsafe { write_volatile(addr_of_mut!(HAS_FAILED), true) }
}

/// The whole screen is green if all was right, and red otherwise.
pub fn show_result() {
    // SAFETY: nobody writes it any more.
    let has_failed = unsafe { read_volatile(addr_of!(HAS_FAILED)) };
    write16(0x0400_0050, 0);
    write16(0x0500_0000, if has_failed { 31 } else { 31 << 5 });
    write16(0x0400_0000, 0);
}

pub fn print(text: Arguments) {
    let mut log = Log(0);
    let _ = log.write_fmt(text);
    write8(LOG + log.0, 0);
    write16(LOG_SEND, 0x103);
}

macro_rules! say {
    ($($argument:tt)*) => { $crate::gba::print(format_args!($($argument)*)) };
}
pub(crate) use say;

/// On a console, for how many frames everything can be seen and heard.
pub const HOLD: u32 = if cfg!(feature = "console") { 60 } else { 0 };

/// The picture on the screen now goes to the log, with this number.
pub fn keep_picture(number: u16) {
    for _ in 0..HOLD.max(4) {
        wait_for_frame();
    }
    keep_picture_now(number);
}

pub fn keep_picture_now(number: u16) {
    write16(LOG_PICTURE, number);
}

pub fn keep_sound(number: u16) {
    write16(LOG_SOUND, number);
    for _ in 0..HOLD {
        wait_for_frame();
    }
}

/// The whole screen, in each size, goes to the log. Nothing can be shown after this.
pub fn keep_sizes(number: u16) {
    for _ in 0..4 {
        wait_for_frame();
    }
    write16(LOG_SIZES, number);
}

/// The hypervisor does what it does when the buttons to leave are held.
pub fn leave() {
    write16(LOG_LEAVE, 0);
}

pub fn jump(at: u32) {
    // SAFETY: for games that want to crash.
    unsafe { asm!("bx {}", in(reg) at) }
}

/// How often each interruption has come.
static mut COUNTS: [u32; 14] = [0; 14];
static mut ON_LINE_END: Option<fn()> = None;

pub fn count(line: u32) -> u32 {
    // SAFETY: a whole word.
    unsafe { read_volatile(addr_of!(COUNTS[line as usize])) }
}

pub fn set_line_end(call: Option<fn()>) {
    // SAFETY: a whole word.
    unsafe { write_volatile(addr_of_mut!(ON_LINE_END), call) }
}

#[unsafe(no_mangle)]
extern "C" fn interruption(flags: u32) {
    for line in 0..14 {
        if flags >> line & 1 != 0 {
            // SAFETY: only this function writes it, and it does not interrupt itself.
            unsafe { COUNTS[line as usize] += 1 };
        }
    }
    if flags & 2 != 0
        // SAFETY: a whole word.
        && let Some(call) = unsafe { read_volatile(addr_of!(ON_LINE_END)) }
    {
        call();
    }
}

pub fn enable_interrupts() {
    write16(0x0400_0004, 1 << 3);
    write16(0x0400_0200, 1);
    write16(0x0400_0208, 1);
}

pub fn wait_for_frame() {
    // SAFETY: the BIOS keeps the other registers.
    unsafe {
        asm!("swi 5", out("r0") _, out("r1") _, out("r2") _, out("r3") _);
    }
}

pub fn copy(from: u32, to: u32, control: u32) {
    write32(0x0400_00D4, from);
    write32(0x0400_00D8, to);
    write32(0x0400_00DC, control);
}

/// Memory that is not in the small one.
#[unsafe(link_section = ".big")]
static mut ROOM: [u32; 0x2000] = [0; 0x2000];

pub const ROOM_LEN: u32 = 0x8000;

pub fn room() -> u32 {
    addr_of!(ROOM) as u32
}
