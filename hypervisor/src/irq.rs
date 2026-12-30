//! Interruptions: those of the console, and those that the game gets.

use crate::hardware::{self, IE, IF, read32, write32};
use crate::{Global, game, timers, video};
use gba_core::cpu::{IRQ_OFF, LR, PC, Regs, SP};

pub const VBLANK: u16 = 1;
pub const HBLANK: u16 = 1 << 1;
pub const VCOUNT: u16 = 1 << 2;
pub const TIMER: u16 = 1 << 3;
pub const SERIAL: u16 = 1 << 7;
pub const DMA: u16 = 1 << 8;
pub const KEYS: u16 = 1 << 12;
const TIMERS: u32 = 0x78;

/// What the game has set, and what waits for it.
struct Lines {
    enabled: u16,
    raised: u16,
    is_on: bool,
}

#[unsafe(link_section = ".dtcm")]
static LINES: Global<Lines> = Global::new(Lines {
    enabled: 0,
    raised: 0,
    is_on: false,
});

pub fn reset() {
    let lines = LINES.get();
    (lines.enabled, lines.raised, lines.is_on) = (0, 0, false);
    choose();
}

#[inline(always)]
pub fn raise(line: u16) {
    LINES.get().raised |= line;
}

/// Whether the game would wake up.
#[inline(always)]
pub fn is_raised() -> bool {
    let lines = LINES.get();
    lines.enabled & lines.raised != 0
}

pub fn read(at: u32) -> u16 {
    let lines = LINES.get();
    match at {
        0x200 => lines.enabled,
        0x202 => lines.raised,
        _ => lines.is_on.into(),
    }
}

#[inline(always)]
pub fn write(at: u32, value: u16) {
    let lines = LINES.get();
    match at {
        0x200 => {
            lines.enabled = value & 0x3FFF;
            choose();
        }
        0x202 => lines.raised &= !value,
        _ => lines.is_on = value & 1 != 0,
    }
}

pub fn turn_on() {
    LINES.get().is_on = true;
}

pub fn is_enabled(line: u16) -> bool {
    LINES.get().enabled & line != 0
}

/// Which ones of the console are needed. Those that show the picture always are.
pub fn choose() {
    let mut wanted = u32::from(VBLANK | VCOUNT);
    if video::wants_every_line() {
        wanted |= u32::from(HBLANK);
    }
    wanted |= timers::interrupts();
    wanted |= u32::from(LINES.get().enabled & KEYS);
    write32(IE, wanted);
}

/// Answers the console.
#[inline(always)]
pub fn serve() {
    let flags = read32(IE) & read32(IF);
    write32(IF, flags);
    if flags & u32::from(HBLANK) != 0 {
        video::on_line_end();
    }
    if flags & u32::from(VCOUNT) != 0 {
        video::on_line();
    }
    if flags & u32::from(VBLANK) != 0 {
        video::show();
        hardware::drain_messages();
    }
    raise((flags & (TIMERS | u32::from(KEYS))) as u16);
}

/// Something long goes on: the sound and the picture have to go on too. During an interrupt,
/// no other one can come, since both would need the same registers.
pub fn with_interrupts<T>(work: impl FnOnce() -> T) -> T {
    const MODE: u32 = 0x1F;
    const INTERRUPT: u32 = 0x12;
    let before = hardware::state();
    if before & MODE != INTERRUPT {
        hardware::set_state(before & !IRQ_OFF);
    }
    let result = work();
    hardware::set_state(before);
    result
}

/// Waits until one comes that the game wants.
pub fn wait() {
    while !is_raised() {
        #[cfg(feature = "measure")]
        crate::measure::within(crate::measure::Kind::Rest, hardware::wait);
        #[cfg(not(feature = "measure"))]
        hardware::wait();
        serve();
    }
}

/// Interrupts the game, if there is a reason and it lets us.
#[inline(always)]
pub fn deliver(regs: &mut Regs) {
    let lines = LINES.get();
    if lines.enabled & lines.raised != 0 && lines.is_on && game::is_open() {
        enter(regs);
    }
}

/// What the BIOS does before it calls the function of the game.
#[unsafe(link_section = ".itcm")]
#[inline(never)]
fn enter(regs: &mut Regs) {
    // Some games change their code without telling anybody. This often enough hides it.
    hardware::forget_code();
    let back = regs.r[PC].wrapping_add(4);
    game::enter(regs, game::IRQ, back);
    let kept = [0, 1, 2, 3, 12, LR].map(|i| regs.r[i]);
    let sp = regs.r[SP].wrapping_sub(24);
    regs.r[SP] = sp;
    for (i, value) in kept.into_iter().enumerate() {
        write32(stack(sp) + i * 4, value);
    }
    regs.r[0] = 0x0400_0000;
    regs.r[LR] = game::AFTER_INTERRUPT;
    regs.r[PC] = read32(0x0300_7FFC) & !3;
}

/// It has returned.
#[inline(always)]
pub fn leave(regs: &mut Regs) {
    let sp = regs.r[SP];
    for (i, register) in [0, 1, 2, 3, 12, LR].into_iter().enumerate() {
        regs.r[register] = read32(stack(sp) + i * 4);
    }
    regs.r[SP] = sp.wrapping_add(24);
    let back = regs.r[LR].wrapping_sub(4);
    let state = *game::saved();
    game::set_state(regs, state);
    regs.r[PC] = back;
}

/// Always in the small memory, whatever the game has done to its stack.
#[inline(always)]
fn stack(sp: u32) -> usize {
    match sp >> 24 {
        2 => 0x0200_0000 | sp as usize & 0x3_FFFC,
        _ => 0x0300_0000 | sp as usize & 0x7FFC,
    }
}
