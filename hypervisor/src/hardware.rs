//! The registers of the console, and the few instructions that Rust does not know.

use crate::boot;
use core::arch::{asm, global_asm};
use core::ptr::{read_volatile, write_volatile};

pub const DISPCNT: usize = 0x0400_0000;
pub const DISPSTAT: usize = 0x0400_0004;
pub const VCOUNT: usize = 0x0400_0006;
pub const BG2CNT: usize = 0x0400_000C;
pub const BG2_AFFINE: usize = 0x0400_0020;
pub const DISPCAPCNT: usize = 0x0400_0064;
pub const MASTER_BRIGHT: usize = 0x0400_006C;
pub const DMA: usize = 0x0400_00B0;
pub const TIMERS: usize = 0x0400_0100;
pub const KEYINPUT: usize = 0x0400_0130;
pub const KEYCNT: usize = 0x0400_0132;
pub const PXI_SYNC: usize = 0x0400_0180;
const PXI_CNT: usize = 0x0400_0184;
const PXI_RECV: usize = 0x0410_0000;
const EXMEMCNT: usize = 0x0400_0204;
pub const IME: usize = 0x0400_0208;
pub const IE: usize = 0x0400_0210;
pub const IF: usize = 0x0400_0214;
pub const VRAMCNT: usize = 0x0400_0240;
const WRAMCNT: usize = 0x0400_0247;
pub const POWCNT: usize = 0x0400_0304;
const SCFG_CLK: usize = 0x0400_4004;
const MBK_MAPS: usize = 0x0400_4054;
/// The second picture has the same registers.
pub const SECOND: usize = 0x1000;

/// These are only for registers and for the memory of the game, at addresses that this program
/// works out itself.
#[inline(always)]
pub fn read8(at: usize) -> u8 {
    // SAFETY: see above.
    unsafe { read_volatile(at as *const u8) }
}
#[inline(always)]
pub fn read16(at: usize) -> u16 {
    // SAFETY: see above.
    unsafe { read_volatile(at as *const u16) }
}
#[inline(always)]
pub fn read32(at: usize) -> u32 {
    // SAFETY: see above.
    unsafe { read_volatile(at as *const u32) }
}
#[inline(always)]
pub fn write8(at: usize, value: u8) {
    // SAFETY: see above.
    unsafe { write_volatile(at as *mut u8, value) }
}
#[inline(always)]
pub fn write16(at: usize, value: u16) {
    // SAFETY: see above.
    unsafe { write_volatile(at as *mut u16, value) }
}
#[inline(always)]
pub fn write32(at: usize, value: u32) {
    // SAFETY: see above.
    unsafe { write_volatile(at as *mut u32, value) }
}

/// Everything as the game expects it, whatever ran before.
pub fn reset() {
    write32(IME, 0);
    write32(IE, 0);
    for i in 0..4 {
        write32(DMA + i * 12 + 8, 0);
        write32(TIMERS + i * 4, 0);
    }
    write16(KEYCNT, 0);
    if boot().is_dsi != 0 {
        // The memory of the DSi goes away from where that of the game has to be.
        for i in 0..3 {
            write32(MBK_MAPS + i * 4, 0);
        }
        speed_up();
    }
    // The shared memory is all for this processor.
    write8(WRAMCNT, 0);
    // The cartridge slot and the main memory first serve this processor.
    write16(EXMEMCNT, read16(EXMEMCNT) & !(1 << 7 | 1 << 15));
    write32(IF, u32::MAX);
    write32(IME, 1);
}

/// The processor of the DSi can go twice as fast. It must not read instructions from outside
/// while this changes.
#[unsafe(link_section = ".itcm")]
#[inline(never)]
fn speed_up() {
    write16(SCFG_CLK, read16(SCFG_CLK) | 1);
    for _ in 0..64 {
        // SAFETY: nothing.
        unsafe { asm!("nop", options(nomem, nostack)) };
    }
}

/// Reads and forgets what the system library on the ARM7 still sends.
pub fn drain_messages() {
    while read32(PXI_CNT) & 1 << 8 == 0 {
        read32(PXI_RECV);
    }
}

/// Until the next interrupt, even if they are off.
#[inline(always)]
pub fn wait() {
    // SAFETY: only waits.
    unsafe { asm!("mcr p15, 0, {}, c7, c0, 4", in(reg) 0, options(nostack)) }
}

/// Everything that was written is in memory after this.
#[inline(always)]
pub fn drain_writes() {
    // SAFETY: only waits.
    unsafe { asm!("mcr p15, 0, {}, c7, c10, 4", in(reg) 0, options(nostack)) }
}

/// Reads after this do not come from the cache. Nothing is lost, since what is written goes to
/// memory at once.
#[inline(always)]
pub fn forget(at: usize, len: usize) {
    let mut line = at & !31;
    while line < at + len {
        // SAFETY: see above.
        unsafe { asm!("mcr p15, 0, {}, c7, c6, 1", in(reg) line, options(nostack)) }
        line += 32;
    }
}

/// The same for instructions, after some may have changed.
#[inline(always)]
pub fn forget_code() {
    // SAFETY: they are read again.
    unsafe { asm!("mcr p15, 0, {}, c7, c5, 0", in(reg) 0, options(nostack)) }
}

/// The same, only for the instruction at this address and those around it.
#[inline(always)]
pub fn forget_code_at(at: usize) {
    // SAFETY: as above.
    unsafe { asm!("mcr p15, 0, {}, c7, c5, 1", in(reg) at & !31, options(nostack)) }
}

/// The mode of the processor, and whether interrupts can come.
#[inline(always)]
pub fn state() -> u32 {
    let state: u32;
    // SAFETY: only reads.
    unsafe { asm!("mrs {}, cpsr", out(reg) state, options(nostack)) }
    state
}

/// Only for what [`state`] has returned, with or without interrupts.
#[inline(always)]
pub fn set_state(state: u32) {
    // SAFETY: there is a stack for them, and what they use is not used here.
    unsafe { asm!("msr cpsr_c, {}", in(reg) state, options(nostack)) }
}

unsafe extern "C" {
    /// Both addresses are multiples of 4, and so is the length, in bytes. From the first word
    /// to the last.
    fn copy_words(from: usize, to: usize, len: usize);
    fn fill_words(to: usize, value: u32, len: usize);
    /// Copies pictures made of points, whose highest bit means something else on the DS. The
    /// length is a multiple of 32.
    fn copy_points(from: usize, to: usize, len: usize);
}

/// See [`copy_words`]. Only for memory of the game.
pub fn copy(from: usize, to: usize, len: usize) {
    // SAFETY: the callers check where the memory of the game ends.
    unsafe { copy_words(from, to, len) }
}
pub fn fill(to: usize, value: u32, len: usize) {
    // SAFETY: as above.
    unsafe { fill_words(to, value, len) }
}
pub fn copy_picture(from: usize, to: usize, len: usize) {
    // SAFETY: as above.
    unsafe { copy_points(from, to, len) }
}

global_asm!(
    r#"
    .section .itcm.copy, "ax"
    .arm
    .global copy_words
copy_words:
    subs r2, r2, #32
    blo 2f
    @ A block at once would read what it has yet to write.
    sub r3, r1, r0
    cmp r3, #32
    blo 2f
    stmdb sp!, {{r4-r10}}
1:  ldmia r0!, {{r3-r10}}
    stmia r1!, {{r3-r10}}
    subs r2, r2, #32
    bhs 1b
    ldmia sp!, {{r4-r10}}
2:  adds r2, r2, #32
    bxeq lr
3:  ldr r3, [r0], #4
    str r3, [r1], #4
    subs r2, r2, #4
    bhi 3b
    bx lr

    .global fill_words
fill_words:
    stmdb sp!, {{r4-r9}}
    mov r3, r1
    mov r4, r1
    mov r5, r1
    mov r6, r1
    mov r7, r1
    mov r8, r1
    mov r9, r1
    subs r2, r2, #32
    blo 2f
1:  stmia r0!, {{r1, r3-r9}}
    subs r2, r2, #32
    bhs 1b
2:  adds r2, r2, #32
    beq 4f
3:  str r1, [r0], #4
    subs r2, r2, #4
    bhi 3b
4:  ldmia sp!, {{r4-r9}}
    bx lr

    .global copy_points
copy_points:
    stmdb sp!, {{r4-r11}}
    mov r3, #0x8000
    orr r3, r3, r3, lsl #16
1:  ldmia r0!, {{r4-r11}}
    orr r4, r4, r3
    orr r5, r5, r3
    orr r6, r6, r3
    orr r7, r7, r3
    orr r8, r8, r3
    orr r9, r9, r3
    orr r10, r10, r3
    orr r11, r11, r3
    stmia r1!, {{r4-r11}}
    subs r2, r2, #32
    bhi 1b
    ldmia sp!, {{r4-r11}}
    bx lr
"#
);
