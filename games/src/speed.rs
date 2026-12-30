//! How long things take, in cycles of the GBA, as the game itself measures them.

use crate::call;
use crate::gba::*;
use core::arch::asm;

const IO: u32 = 0x0400_0000;
const VRAM: u32 = 0x0600_0000;

/// The first two timers together count every cycle.
fn cycles(work: impl FnOnce()) -> u32 {
    write16(IO + 0x102, 0);
    write16(IO + 0x106, 0);
    write16(IO + 0x100, 0);
    write16(IO + 0x104, 0);
    write16(IO + 0x106, 0x84);
    write16(IO + 0x102, 0x80);
    work();
    write16(IO + 0x102, 0);
    u32::from(read16(IO + 0x104)) << 16 | u32::from(read16(IO + 0x100))
}

fn tell(name: &str, all: u32, count: u32) {
    let tenths = all.saturating_mul(10) / count;
    say!("@@ speed {name}: {}.{}", tenths / 10, tenths % 10);
}

/// The same access, 2000 times. The loop itself takes four instructions.
macro_rules! repeat {
    ($name:literal, $op:literal, $at:expr, $step:expr) => {{
        let all = cycles(|| {
            // SAFETY: only for places that exist, which the game does not use meanwhile.
            unsafe {
                asm!("2:", $op, "adds {at}, {at}, {step}", "subs {left}, #1", "bne 2b",
                    at = inout(reg) $at => _, step = in(reg) $step, left = inout(reg) 2000 => _,
                    value = inout(reg) 0 => _);
            }
        });
        tell($name, all, 2000);
    }};
}

/// Runs in the small memory, with instructions of 32 bits.
#[unsafe(link_section = ".fast.spin")]
#[unsafe(naked)]
#[instruction_set(arm::a32)]
extern "C" fn spin(count: u32) {
    core::arch::naked_asm!("1:", "subs r0, r0, #1", "bne 1b", "bx lr")
}

pub fn run() {
    let room = room();
    repeat!("nothing", "adds {value}, #0", room, 0);
    let all = cycles(|| spin(20_000));
    tell("a turn in the small memory", all, 20_000);
    repeat!("read a register", "ldrh {value}, [{at}]", IO + 6, 0);
    repeat!("write a register", "strh {value}, [{at}]", IO + 0x10, 0);
    repeat!("read the cartridge", "ldr {value}, [{at}]", 0x0800_0200, 0);
    repeat!("read the large memory", "ldr {value}, [{at}]", room, 0);
    repeat!("read it all over", "ldr {value}, [{at}]", 0x0200_0000, 128);
    repeat!("write the large memory", "str {value}, [{at}]", room, 4);
    repeat!("write a picture", "strh {value}, [{at}]", VRAM, 2);

    let all = cycles(|| (0..500).for_each(|i| _ = call!("6", 1_000_000 + i, 7, 0, 0)));
    tell("a division by the BIOS", all, 500);
    let all = cycles(|| (0..20).for_each(|_| copy(0x0800_0000, room, 1 << 31 | 1 << 26 | 1024)));
    tell("copy 4 KB of the cartridge", all, 20);
    let all = cycles(|| (0..20).for_each(|_| copy(room, VRAM, 1 << 31 | 1 << 26 | 1024)));
    tell("copy 4 KB to a picture", all, 20);
    let all = cycles(|| (0..20).for_each(|_| _ = call!("12", room, VRAM, 1024, 0)));
    tell("the same by the BIOS", all, 20);

    // Eight letters, each as it is, and so on.
    let packed = room + 0x4000;
    write32(packed, 4096 << 8 | 0x10);
    for i in 0..4096 / 8 {
        write8(packed + 4 + i * 9, 0);
        for letter in 1..9 {
            write8(packed + 4 + i * 9 + letter, letter as u8);
        }
    }
    let all = cycles(|| _ = call!("17", packed, room, 0, 0));
    tell("unpack 4 KB", all, 1);

    // The same work, alone and with an interruption at each line.
    let work = || cycles(|| spin(400_000));
    let alone = work();
    let before = count(1);
    write16(IO + 4, 1 << 3 | 1 << 4);
    write16(IO + 0x200, 3);
    let both = work();
    write16(IO + 0x200, 1);
    write16(IO + 4, 1 << 3);
    let times = count(1) - before;
    tell("an interruption", both.saturating_sub(alone), times.max(1));
}
