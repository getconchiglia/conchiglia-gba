//! Instructions that change the register with the address. Where the processor stops at one,
//! the ARM9 leaves that register as it was, and the hypervisor relies on it. melonDS (1.1) does
//! not, so this only makes sense on a console.

use crate::checks::same;
use crate::gba::*;
use core::arch::asm;

const LAYER: u32 = 0x0400_0008;

#[used]
#[unsafe(link_section = ".cartridge")]
static WORDS: [u32; 4] = [0x0403_0201, 0x1413_1211, 0x2423_2221, 0x3433_3231];

pub fn run() {
    let from = WORDS.as_ptr() as u32;
    let mut at = from;
    let (a, b): (u32, u32);
    // SAFETY: all of these only touch the words above, or registers for a layer.
    unsafe {
        asm!("ldr {0}, [{0}, #4]", inout(reg) at);
        same("into its own address", at, WORDS_1);
        at = from;
        asm!("ldrh {0}, [{0}, #2]", inout(reg) at);
        same("half a word", at, 0x0403);
        at = from;
        asm!("ldrb {0}, [{0}, #1]", inout(reg) at);
        same("a byte", at, 2);
        at = from;
        asm!("ldmia {at}!, {{r2, r3}}", at = inout(reg) at, out("r2") a, out("r3") b);
        same("a list", b, WORDS_1);
        same("its first", a, 0x0403_0201);
        same("the address after a list", at, from + 8);
        at = LAYER;
        asm!("stmia {at}!, {{r2, r3}}", at = inout(reg) at,
            in("r2") 0x0002_0001, in("r3") 0x0004_0003);
        same("the address after writing", at, LAYER + 8);
    }
    same("what was written", read32(LAYER + 4), 0x0004_0003);
    write32(LAYER, 0);
    write32(LAYER + 4, 0);
}

const WORDS_1: u32 = 0x1413_1211;
