//! Things that have a right answer.

use crate::call;
use crate::gba::{self, *};

const IO: u32 = 0x0400_0000;
const PALETTE: u32 = 0x0500_0000;
const VRAM: u32 = 0x0600_0000;

fn check(name: &str, is_right: bool) {
    if is_right {
        say!("@@ ok {name}");
    } else {
        gba::fail();
        say!("@@ FAIL {name}");
    }
}

pub fn same(name: &str, value: u32, wanted: u32) {
    if value == wanted {
        say!("@@ ok {name}");
    } else {
        gba::fail();
        say!("@@ FAIL {name}: {value:08x} and not {wanted:08x}");
    }
}

/// In the cartridge. The compiler must not know what is there.
#[used]
#[unsafe(link_section = ".cartridge")]
static BYTES: [u8; 16] = [1, 2, 3, 0x84, 5, 6, 7, 0x88, 9, 10, 11, 12, 13, 14, 15, 16];

pub fn run() {
    registers();
    memory();
    nothing();
    copies();
    system();
    interruptions();
    timers();
    long_copies();
}

fn registers() {
    write16(IO + 0x08, 0x1F83);
    same("a layer is read back", read16(IO + 0x08).into(), 0x1F83);
    write8(IO + 0x09, 0x05);
    same("half a register", read16(IO + 0x08).into(), 0x0583);
    write32(IO + 0x48, 0x1234_3F3F);
    same("two registers", read32(IO + 0x48), 0x1234_3F3F);
    same("no buttons", read16(IO + 0x130).into(), 0x03FF);
    write32(IO + 0x48, 0);
    write16(IO + 0x08, 0);
}

fn memory() {
    let bytes = BYTES.as_ptr() as u32;
    same("a byte of the cartridge", read8(bytes + 3).into(), 0x84);
    same("two bytes", read16(bytes + 4).into(), 0x0605);
    same("four bytes", read32(bytes + 8), 0x0C0B_0A09);
    let signed: i32;
    let turned: u32;
    // SAFETY: reads what is there, with instructions of 16 bits.
    unsafe {
        core::arch::asm!("ldrsb {0}, [{1}, {2}]", out(reg) signed, in(reg) bytes, in(reg) 3);
        core::arch::asm!("ldr {0}, [{1}]", out(reg) turned, in(reg) bytes + 1);
    }
    same("a byte with a sign", signed as u32, 0xFFFF_FF84);
    same("an odd address turns", turned, 0x0184_0302);
    write16(PALETTE + 0x20, 0x5A5A);
    same("the palette", read16(PALETTE + 0x20).into(), 0x5A5A);
    write16(VRAM + 0x1_0100, 0x1234);
    same(
        "a sprite is read back",
        read16(VRAM + 0x1_0100).into(),
        0x1234,
    );
    same(
        "the video memory repeats",
        read16(VRAM + 0x1_8100).into(),
        0x1234,
    );
    write16(0x0700_0010, 0x4321);
    same("where the sprites are", read16(0x0700_0010).into(), 0x4321);
    write16(0x0700_0010, 0);
    write32(gba::room(), 0xCAFE_F00D);
    same("the large memory", read32(gba::room()), 0xCAFE_F00D);
    write8(0x0E00_0123, 0x77);
    same("the save", read8(0x0E00_0123).into(), 0x77);
}

/// Where there is no memory, the last instruction that the processor has read is still there: two
/// after the one that looks for something. Games that follow an address they do not have find it.
fn nothing() {
    const NOWHERE: u32 = 0xE000_0000;
    let [word, half, byte, wide]: [u32; 4];
    // SAFETY: reads where nothing is, and does nothing else.
    unsafe {
        core::arch::asm!("ldr {}, [{}]", ".short 0x46C0, 0x46C0", out(reg) word, in(reg) NOWHERE);
        core::arch::asm!("ldrh {}, [{}]", ".short 0x46C0, 0x46C0", out(reg) half, in(reg) NOWHERE);
        core::arch::asm!("ldrb {}, [{}]", ".short 0x46C0, 0x46C0", out(reg) byte, in(reg) NOWHERE + 1);
        // The same with instructions of 32 bits.
        core::arch::asm!(
            ".balign 4",
            "bx pc",
            ".short 0x46C0",
            ".arm",
            "ldr {0}, [{1}]",
            ".word 0xE1A00000, 0xE1A01001",
            "add {2}, pc, #1",
            "bx {2}",
            ".thumb",
            out(reg) wide, in(reg) NOWHERE, out(reg) _,
        );
    }
    same("a word where nothing is", word, 0x46C0_46C0);
    same("half a word where nothing is", half, 0x46C0);
    same("a byte where nothing is", byte, 0x46);
    same("the same with 32 bits", wide, 0xE1A0_1001);
}

fn copies() {
    let bytes = BYTES.as_ptr() as u32;
    let room = gba::room();
    copy(bytes, room, 1 << 31 | 1 << 26 | 4);
    same("a copy of words", read32(room + 4), 0x8807_0605);
    same("the channel is off", read16(IO + 0xDE).into(), 0x0400);
    copy(bytes + 2, room, 1 << 31 | 3);
    same("a copy of halves", read32(room), 0x0605_8403);
    copy(bytes, room + 0x20, 1 << 31 | 1 << 26 | 1 << 24 | 8);
    same("the same word again", read32(room + 0x3C), 0x8403_0201);
    copy(
        room + 0x3C,
        room + 0x5C,
        1 << 31 | 1 << 26 | 1 << 23 | 1 << 21 | 8,
    );
    same("backwards", read32(room + 0x40), 0x8403_0201);
    copy(bytes, VRAM + 0x1_0000, 1 << 31 | 1 << 26 | 4);
    same("into the sprites", read32(VRAM + 0x1_0008), 0x0C0B_0A09);
    // At the end of a frame.
    write32(room, 0);
    copy(bytes, room, 1 << 31 | 1 << 26 | 1 << 28 | 1);
    let at_once = read32(room);
    wait_for_frame();
    check(
        "a copy that waits",
        at_once == 0 && read32(room) == 0x8403_0201,
    );
}

fn system() {
    let minus_7 = -7_i32;
    let [a, b, _, d] = call!("6", minus_7, 2, 0, 0);
    check("a division", (a as i32, b as i32, d) == (-3, -1, 3));
    same("a root", call!("8", 1_000_000, 0, 0, 0)[0], 1000);
    same("an angle", call!("10", 0x100, 0x100, 0, 0)[0], 0x2000);
    let bytes = BYTES.as_ptr() as u32;
    let room = gba::room();
    call!("11", bytes, room, 1 << 26 | 4, 0);
    same("words by the BIOS", read32(room + 12), 0x100F_0E0D);
    write32(room, 0x1111_1111);
    call!("12", room, room + 0x40, 1 << 24 | 16, 0);
    same("many words by the BIOS", read32(room + 0x7C), 0x1111_1111);
    // Eight bytes: a letter, then seven times the one before.
    #[used]
    #[unsafe(link_section = ".cartridge")]
    static PACKED: [u32; 3] = [0x0000_0810, 0x0040_4140, 0];
    call!("17", PACKED.as_ptr(), room, 0, 0);
    same("unpacks", read32(room + 4), 0x4141_4141);
    call!("18", PACKED.as_ptr(), VRAM + 0x1_0000, 0, 0);
    same("unpacks a picture", read32(VRAM + 0x1_0004), 0x4141_4141);
    unpack_much();
}

/// 4 KB, to several places. Each group is two bytes, and then six times the 18 bytes that begin
/// two before.
fn unpack_much() {
    const LEN: u32 = 0x1000;
    const GROUP: u32 = 2 + 6 * 18;
    let wanted = |i: u32| (i / GROUP + 1 + (i % GROUP & 1) * 0x80) as u8;
    let packed = room();
    write32(packed, LEN << 8 | 0x10);
    for i in 0..LEN.div_ceil(GROUP) {
        let at = packed + 4 + i * 15;
        write8(at, 0x3F);
        write8(at + 1, wanted(i * GROUP));
        write8(at + 2, wanted(i * GROUP + 1));
        for again in 0..6 {
            write8(at + 3 + again * 2, 0xF0);
            write8(at + 4 + again * 2, 1);
        }
    }
    let wrong = |to: u32| (0..LEN).filter(|i| read8(to + i) != wanted(*i)).count() as u32;
    let to = packed + 0x4000;
    call!("17", packed, to, 0, 0);
    same("unpacks much", wrong(to), 0);
    call!("17", packed, to + 0x1001, 0, 0);
    same("to an odd address", wrong(to + 0x1001), 0);
    same("and nothing before", wrong(to), 0);
    // From the backgrounds into the sprites, which are somewhere else on the DS.
    let to = VRAM + 0xF800;
    call!("18", packed, to, 0, 0);
    same("across two kinds of pictures", wrong(to), 0);
    write32(packed, 0);
    call!("12", packed, to, 1 << 24 | LEN / 4, 0);
}

fn interruptions() {
    // Every line of a frame.
    write16(IO + 0x04, 1 << 3 | 1 << 4 | 1 << 5 | 100 << 8);
    write16(IO + 0x200, 7);
    wait_for_frame();
    let before = [0, 1, 2].map(count);
    for _ in 0..10 {
        wait_for_frame();
    }
    let after = [0, 1, 2].map(count);
    same("ten frames", after[0] - before[0], 10);
    let lines = after[1] - before[1];
    // With `measure`, everything takes longer, and some may be missing.
    let least = if cfg!(feature = "console") { 1 } else { 2279 };
    check("all lines", (least..=2281).contains(&lines));
    say!("@@ lines {lines} of 2280");
    same("a line that was asked for", after[2] - before[2], 10);
    write16(IO + 0x200, 1);
    write16(IO + 0x04, 1 << 3);
    // Waiting for a line without interruptions.
    while read16(IO + 0x06) != 159 {}
    while read16(IO + 0x06) != 160 {}
    let status = read16(IO + 0x04);
    check("after the picture", status & 1 != 0);
    while read16(IO + 0x06) != 227 {}
    check("the last line", read16(IO + 0x04) & 1 == 0);
}

fn timers() {
    // 1024 cycles for each step, and the next counts how often it is full.
    write16(IO + 0x100, 0xFFF0);
    write16(IO + 0x104, 0);
    write16(IO + 0x106, 0x84);
    write16(IO + 0x102, 0x83);
    wait_for_frame();
    let before = read16(IO + 0x104);
    for _ in 0..10 {
        wait_for_frame();
    }
    let steps = read16(IO + 0x104) - before;
    // 280896 cycles for each frame, 16384 for each step.
    check("the time of ten frames", (170..=172).contains(&steps));
    say!("@@ steps {steps}");
    write16(IO + 0x102, 0);
    write16(IO + 0x106, 0);
    let kept = read16(IO + 0x104).wrapping_sub(before);
    check(
        "a timer that has stopped",
        (steps..=steps + 2).contains(&kept),
    );
    // With an interruption.
    let before = count(4);
    write16(IO + 0x104, 0u16.wrapping_sub(16384));
    write16(IO + 0x200, 1 | 1 << 4);
    write16(IO + 0x106, 0xC0);
    for _ in 0..10 {
        wait_for_frame();
    }
    let times = count(4) - before;
    check("a timer interrupts", (169..=173).contains(&times));
    say!("@@ times {times}");
    write16(IO + 0x106, 0);
    write16(IO + 0x200, 1);
}

/// Each takes about a third of a frame. What the picture and the sound need goes on meanwhile.
fn long_copies() {
    let copy_and_wait = || {
        copy(
            BYTES.as_ptr() as u32,
            room(),
            1 << 31 | 1 << 26 | 1 << 22 | 0xA00,
        );
        wait_for_frame();
    };
    copy_and_wait();
    write16(IO + 0x104, 0);
    write16(IO + 0x106, 0x84);
    write16(IO + 0x102, 0x83);
    (0..10).for_each(|_| copy_and_wait());
    let steps = read16(IO + 0x104);
    write16(IO + 0x102, 0);
    write16(IO + 0x106, 0);
    check("ten frames with long copies", (170..=172).contains(&steps));
    say!("@@ steps {steps}");
}
