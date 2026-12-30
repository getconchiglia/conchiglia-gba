//! Runs the code that does not stay in memory, from copies: see `gba_core::far`.

use crate::entry::GAME;
use crate::hardware::{
    drain_writes, forget_code, forget_code_at, read16, read32, write16, write32,
};
use crate::{Global, crash, game, irq, rom};
use core::ptr::addr_of;
use core::slice::from_raw_parts_mut;
use gba_core::cpu::{LR, PC, Regs};
use gba_core::far::{CHUNK, MARGIN, Notes, SLOT, SWITCH, Switch};
use gba_core::far::{branch, call, encode_branch, encode_call, is_branch, is_switch, prepare};

const CHUNKS: usize = 32 * 1024 * 1024 / CHUNK;
const SLOTS: usize = 80;
const NONE: u8 = u8::MAX;
/// Where the game knows its cartridge.
const FIRST: u32 = 0x0800_0000;

/// Where each part of the game is, and which part is in each place.
static SLOT_OF: Global<[u8; CHUNKS]> = Global::new([NONE; CHUNKS]);
static CHUNK_IN: Global<[u16; SLOTS]> = Global::new([0; SLOTS]);
static COUNT: Global<usize> = Global::new(0);
static NOTES: Global<Notes> = Global::new(Notes::NONE);

pub fn start() {
    SLOT_OF.get().fill(NONE);
}

/// How many parts of the game run from copies.
#[cfg(feature = "measure")]
pub fn count() -> usize {
    *COUNT.get()
}

/// Where the code is that begins so many bytes after the beginning of the game.
pub fn place(offset: usize) -> usize {
    let (chunk, inside) = (offset / CHUNK, offset % CHUNK);
    let slot = match SLOT_OF.get()[chunk] {
        NONE => load(chunk, offset),
        slot => slot.into(),
    };
    rom::first_slot() + slot * SLOT + MARGIN + inside
}

fn load(chunk: usize, offset: usize) -> usize {
    let stop = |reason| -> ! {
        // SAFETY: the game does not run.
        crash::stop(reason, unsafe { &*addr_of!(GAME) })
    };
    if offset >= rom::len() {
        stop("The game runs a part that does not exist.");
    }
    let slot = *COUNT.get();
    let place = Some(slot).filter(|slot| *slot < SLOTS);
    let Some(to) = place.and_then(|_| rom::take_slot()) else {
        stop("The code of this game needs more memory.");
    };
    irq::with_interrupts(|| {
        rom::read(chunk * CHUNK - MARGIN, to, SLOT);
        // SAFETY: this memory has just become ours.
        let copy = unsafe { from_raw_parts_mut(to as *mut u32, SLOT / 4) };
        prepare(copy, NOTES.get());
    });
    drain_writes();
    forget_code();
    CHUNK_IN.get()[slot] = chunk as u16;
    SLOT_OF.get()[chunk] = slot as u8;
    *COUNT.get() = slot + 1;
    slot
}

/// The copy at this address, and how far it is from the beginning of its first margin.
fn find(at: usize) -> Option<(usize, usize)> {
    let inside = at.checked_sub(rom::first_slot())?;
    let slot = inside / SLOT;
    (slot < *COUNT.get()).then_some((slot, inside % SLOT))
}

/// Which part of the game this address stands for.
pub fn offset(at: usize) -> Option<usize> {
    let (slot, inside) = find(at)?;
    Some(usize::from(CHUNK_IN.get()[slot]) * CHUNK + inside - MARGIN)
}

/// How much of the game follows this address.
pub fn rest(at: usize) -> Option<usize> {
    let (_, inside) = find(at)?;
    (MARGIN..MARGIN + CHUNK)
        .contains(&inside)
        .then(|| MARGIN + CHUNK - inside)
}

/// The game goes to this address of the cartridge.
#[inline(always)]
pub fn enter(regs: &mut Regs, at: u32) {
    let to = rom::place(at);
    regs.r[PC] = to;
    // In a copy, those functions stop the processor.
    let to = to as usize;
    if regs.is_thumb()
        && find(to).is_none()
        && find(regs.r[LR] as usize).is_some()
        && is_switch(read16(to))
    {
        choose(regs, to);
    }
}

/// If this is a function that chooses one of many cases, does what it would do. It only knows
/// where the table is in the copy, which may end before the table, or before the case.
fn choose(regs: &mut Regs, at: usize) -> bool {
    let rest = core::array::from_fn(|i| read16(at + 2 + i * 2));
    let Some(switch) = Switch::find(&rest) else {
        return false;
    };
    let back = rom::original(regs.r[LR]);
    let place = switch.place(back, regs.r[0]);
    let value = match switch.size {
        1 => u32::from(rom::read16(place)) >> ((place & 1) * 8),
        2 => rom::read16(place).into(),
        _ => rom::read32(place),
    };
    let to = rom::place(switch.target(back, value));
    regs.r[LR] = to | 1;
    regs.r[PC] = to & !1;
    true
}

/// The processor has stopped at the end of a copy, or at something that leads out of it. If so,
/// the game goes on where it wanted to.
pub fn go_on(regs: &mut Regs) -> bool {
    let at = regs.r[PC] as usize;
    let Some((_, inside)) = find(at) else {
        return false;
    };
    let here = offset(at).unwrap_or(0);
    if !(MARGIN..MARGIN + CHUNK).contains(&inside) {
        regs.r[PC] = rom::place(here as u32);
        true
    } else if regs.is_thumb() {
        go_on_with_16(regs, at, here)
    } else {
        go_on_with_32(regs, at, here)
    }
}

fn go_on_with_16(regs: &mut Regs, at: usize, here: usize) -> bool {
    let first = read16(at);
    if first == SWITCH {
        return choose(regs, at);
    }
    let Some(distance) = call(first, read16(at + 2)) else {
        return false;
    };
    let to = ((here + 4) as u32).wrapping_add_signed(distance);
    regs.r[LR] = (at as u32 + 4) | 1;
    enter(regs, to);
    let is_there = regs.r[PC] == rom::place(to);
    // From now on, the processor finds its way alone, if it is not too far.
    let distance = regs.r[PC].wrapping_sub(at as u32 + 4) as i32;
    if let Some([first, second]) = encode_call(distance).filter(|_| is_there) {
        write16(at, first);
        write16(at + 2, second);
        drain_writes();
        forget_code_at(at);
        forget_code_at(at + 2);
    }
    true
}

fn go_on_with_32(regs: &mut Regs, at: usize, here: usize) -> bool {
    let hidden = read32(at);
    if !is_branch(hidden) {
        return false;
    }
    if !game::holds(regs, hidden) {
        regs.r[PC] += 4;
        return true;
    }
    let op = rom::read32(FIRST | here as u32);
    let to = rom::place(((here + 8) as u32).wrapping_add_signed(branch(op)));
    if op & 1 << 24 != 0 {
        regs.r[LR] = at as u32 + 4;
    }
    regs.r[PC] = to;
    write32(at, encode_branch(op, to.wrapping_sub(at as u32 + 8) as i32));
    drain_writes();
    forget_code_at(at);
    true
}
