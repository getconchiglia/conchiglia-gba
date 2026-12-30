//! The modes of the processor, which the game believes to change.

use crate::entry::GAME;
use crate::hardware::{fill, write32};
use crate::{Global, io, irq, rom};
use core::ptr::addr_of_mut;
use gba_core::cpu::{CARRY, IRQ_OFF, LR, PC, Regs, SP, THUMB};
use gba_core::patch::Op;

/// Two addresses in the BIOS, where the game never has anything to do. An interruption returns
/// to the first.
pub const AFTER_INTERRUPT: u32 = 0x138;
/// The game waits here for one.
pub const WAITING: u32 = 0x344;

const FLAGS: u32 = 0xF000_0000;
pub const USER: u32 = 0x10;
pub const IRQ: u32 = 0x12;
pub const SUPERVISOR: u32 = 0x13;
const SYSTEM: u32 = 0x1F;
/// The mode, and whether interruptions are off.
const LOW: u32 = 0xDF;

#[derive(Clone, Copy)]
struct Bank {
    sp: u32,
    lr: u32,
    saved: u32,
}

struct Modes {
    /// The low bits of the state of the processor.
    low: u32,
    /// Those of the current mode are in the registers.
    banks: [Bank; 6],
}

#[unsafe(link_section = ".dtcm")]
static MODES: Global<Modes> = Global::new(Modes {
    low: 0,
    banks: [Bank {
        sp: 0,
        lr: 0,
        saved: 0,
    }; 6],
});

fn bank(mode: u32) -> usize {
    match mode & 0x1F {
        0x11 => 1,
        IRQ => 2,
        SUPERVISOR => 3,
        0x17 => 4,
        0x1B => 5,
        _ => 0,
    }
}

/// Whether the game lets interruptions in.
#[inline(always)]
pub fn is_open() -> bool {
    MODES.get().low & IRQ_OFF == 0
}

/// The state of the processor as the game sees it.
#[inline(always)]
pub fn state(regs: &Regs) -> u32 {
    regs.cpsr & (FLAGS | THUMB) | MODES.get().low
}

/// Changes the mode, and with it some registers.
#[inline(always)]
pub fn set_state(regs: &mut Regs, state: u32) {
    let modes = MODES.get();
    let (from, to) = (bank(modes.low), bank(state));
    if from != to {
        modes.banks[from].sp = regs.r[SP];
        modes.banks[from].lr = regs.r[LR];
        regs.r[SP] = modes.banks[to].sp;
        regs.r[LR] = modes.banks[to].lr;
    }
    modes.low = state & LOW;
    regs.cpsr = state & (FLAGS | THUMB) | USER;
}

/// What the current mode will go back to.
#[inline(always)]
pub fn saved() -> &'static mut u32 {
    let modes = MODES.get();
    &mut modes.banks[bank(modes.low)].saved
}

/// Goes into another mode, as the processor does by itself.
#[inline(always)]
pub fn enter(regs: &mut Regs, mode: u32, back: u32) {
    let before = state(regs);
    set_state(regs, before & FLAGS | mode | IRQ_OFF);
    *saved() = before;
    regs.r[LR] = back;
}

/// Whether an instruction with 32 bits has any effect.
pub fn holds(regs: &Regs, op: u32) -> bool {
    let flag = |bit: u32| regs.cpsr >> bit & 1 != 0;
    let (n, z, c, v) = (flag(31), flag(30), regs.cpsr & CARRY != 0, flag(28));
    let is_true = match op >> 29 {
        0 => z,
        1 => c,
        2 => n,
        3 => v,
        4 => c && !z,
        5 => n == v,
        6 => !z && n == v,
        _ => return true,
    };
    is_true != (op >> 28 & 1 != 0)
}

/// Does what an instruction would do that the loader has marked.
#[inline(always)]
pub fn carry_out(regs: &mut Regs, op: Op) {
    // SAFETY: the processor has just read it.
    let word = unsafe { (regs.r[PC] as *const u32).read_volatile() };
    if !holds(regs, word) {
        return;
    }
    let (value, fields, is_saved) = match op {
        Op::Read { to, saved: false } => {
            regs.r[to & 15] = state(regs);
            return;
        }
        Op::Read { to, saved: true } => {
            regs.r[to & 15] = *saved();
            return;
        }
        Op::Write {
            from,
            fields,
            saved,
        } => (regs.r[from & 15], fields, saved),
        Op::WriteValue {
            value,
            fields,
            saved,
        } => (value, fields, saved),
    };
    let mask = if fields & 1 != 0 { 0xFF } else { 0 } | if fields & 8 != 0 { FLAGS } else { 0 };
    if is_saved {
        let saved = saved();
        *saved = *saved & !mask | value & mask;
    } else {
        // This does not change the kind of instructions.
        let before = state(regs);
        set_state(regs, before & !(mask & !THUMB) | value & mask & !THUMB);
    }
}

/// As the BIOS leaves it. `flags` tells what the game wants to be cleared, as in its call.
pub fn reset(flags: u32) {
    // SAFETY: the game does not run, and nobody else uses its registers here.
    let regs = unsafe { &mut *addr_of_mut!(GAME) };
    *regs = Regs::default();
    if flags == 0 {
        fill(0x0200_0000, 0, 0x4_0000);
        fill(0x0300_0000, 0, 0x8000);
        io::reset();
    } else {
        fill(0x0300_7E00, 0, 0x200);
    }
    irq::reset();
    let modes = MODES.get();
    modes.low = SYSTEM;
    modes.banks[bank(IRQ)].sp = 0x0300_7FA0;
    modes.banks[bank(SUPERVISOR)].sp = 0x0300_7FE0;
    regs.cpsr = USER;
    regs.r[SP] = 0x0300_7F00;
    regs.r[PC] = 0x0800_0000;
    if flags == 2 {
        // To the work memory.
        regs.r[PC] = 0x0200_0000;
    }
    crate::hardware::forget_code();
    // The game may ask how it was started.
    write32(0x0300_7FF8, 0);
}

/// Where the game is, for whoever looks for a mistake.
pub fn describe(regs: &Regs) -> [(&'static str, u32); 6] {
    [
        ("pc", rom::original(regs.r[PC])),
        ("lr", rom::original(regs.r[LR])),
        ("sp", regs.r[SP]),
        ("state", state(regs)),
        ("r0", regs.r[0]),
        ("r1", regs.r[1]),
    ]
}
