//! The functions of the BIOS that games call.

use crate::hardware::{fill, read8, read16, read32, write16};
use crate::memory::{Memory, Plain, plain_source, plain_target, span};
use crate::{Global, dma, game, io, irq, trace};
use gba_core::bios;
use gba_core::cpu::{Bus, IRQ_OFF, LR, PC, Regs};

/// Where the function of the game for interruptions tells which ones there were.
const SEEN: usize = 0x0300_7FF8;
/// What the BIOS says about itself.
const CHECKSUM: u32 = 0xBAAE_187F;
const UP: u16 = 0;
const FIXED: u16 = 2;

/// The interruptions that the game waits for.
static WANTED: Global<u16> = Global::new(0);

/// Unpacks from one address to another, directly if both allow it.
macro_rules! unpack {
    ($how:ident, $from:expr, $to:expr $(, $more:expr)?) => {
        irq::with_interrupts(|| match plain($from, $to) {
            Some((from, to)) => bios::$how(&mut Plain, from, to $(, $more)?),
            None => bios::$how(&mut Memory, $from, $to $(, $more)?),
        })
    };
}

/// Where both really are, if there is nothing special at either.
fn plain(from: u32, to: u32) -> Option<(u32, u32)> {
    let header = plain_source(from, 4).filter(|from| from & 3 == 0)?;
    let len = read32(header as usize) as usize >> 8;
    // Packed data is hardly ever longer than what comes out, and never by so much.
    let source = plain_source(from, len * 2 + 0x400)?;
    Some((source, plain_target(to, len)?))
}

pub fn call(regs: &mut Regs) {
    // With 16 and with 32 bits, the number is two bytes before the next instruction.
    let number = read8(regs.r[PC] as usize - 2);
    let [a, b, c, d] = [0, 1, 2, 3].map(|i| regs.r[i]);
    let memory = &mut Memory;
    match number {
        0x00 => game::reset(if read8(0x0300_7FFA) == 0 { 1 } else { 2 }),
        0x01 => clear(a),
        0x02 | 0x03 | 0x27 => irq::wait(),
        0x04 => wait_for(regs, a != 0, b as u16),
        0x05 => wait_for(regs, true, irq::VBLANK),
        0x06 | 0x07 => {
            let (number, by) = if number == 6 { (a, b) } else { (b, a) };
            let (quotient, rest, positive) = bios::div(number as i32, by as i32);
            regs.r[0] = quotient as u32;
            regs.r[1] = rest as u32;
            regs.r[3] = positive;
        }
        0x08 => regs.r[0] = bios::sqrt(a),
        0x09 => regs.r[0] = bios::arctan(a as i32) as u32,
        0x0A => regs.r[0] = bios::arctan2(a as i32, b as i32),
        0x0B => {
            let how = if c & 1 << 24 != 0 { FIXED } else { UP };
            let is_words = c & 1 << 26 != 0;
            dma::along(a, b, || {
                dma::transfer(a, b, c & 0x1F_FFFF, is_words, how, UP)
            });
        }
        0x0C => {
            let how = if c & 1 << 24 != 0 { FIXED } else { UP };
            let count = (c & 0x1F_FFFF).next_multiple_of(8);
            dma::along(a, b, || dma::transfer(a, b, count, true, how, UP));
        }
        0x0D => regs.r[0] = CHECKSUM,
        0x0E => bios::bg_affine_set(memory, a, b, c),
        0x0F => bios::obj_affine_set(memory, a, b, c, d),
        0x10 => irq::with_interrupts(|| bios::bit_unpack(memory, a, b, c)),
        0x11 | 0x12 => unpack!(lz77, a, b, number == 0x12),
        0x13 => unpack!(huffman, a, b),
        0x14 | 0x15 => unpack!(run_length, a, b, number == 0x15),
        0x16 | 0x17 => unpack!(difference8, a, b, number == 0x17),
        0x18 => unpack!(difference16, a, b),
        0x1F => regs.r[0] = bios::key_to_speed(memory.read32(a.wrapping_add(4) & !3), b, c),
        // Nobody is at the other end of the cable.
        0x25 => regs.r[0] = 1,
        // The level of the sound changes by itself.
        0x19 => {}
        _ => {
            trace!("@@ CALL {number:02x}");
        }
    }
    if matches!(number, 0x0B..=0x18) {
        crate::hardware::forget_code();
    }
}

/// Clears parts of the memory, a bit for each.
fn clear(parts: u32) {
    let has = |bit: u32| parts >> bit & 1 != 0;
    // The end of the small memory belongs to the stacks.
    for (bit, at, len) in [
        (0, 0x0200_0000, 0x4_0000),
        (1, 0x0300_0000, 0x7E00),
        (2, 0x0500_0000, 0x400),
        (3, 0x0600_0000, 0x1_8000),
        (4, 0x0700_0000, 0x400),
    ] {
        if has(bit) {
            clear_memory(at, len);
        }
    }
    io::clear(has(5), has(6), has(7));
}

pub fn clear_memory(at: u32, len: u32) {
    let mut done = 0;
    while done < len {
        let Some((place, room)) = span(at + done, true) else {
            return;
        };
        let piece = room.min((len - done) as usize);
        fill(place, 0, piece);
        done += piece as u32;
    }
}

/// Clears those of `mask` that the game has seen. Returns whether there were any.
fn take(mask: u16) -> bool {
    let seen = read16(SEEN);
    write16(SEEN, seen & !mask);
    seen & mask != 0
}

fn wait_for(regs: &mut Regs, only_new: bool, mask: u16) {
    let back = regs.r[PC];
    game::enter(regs, game::SUPERVISOR, back);
    // The function of the game has to run meanwhile.
    let state = game::state(regs);
    game::set_state(regs, state & !IRQ_OFF);
    regs.r[PC] = game::WAITING;
    *WANTED.get() = mask;
    if only_new {
        take(mask);
    }
    irq::turn_on();
    wait_on(regs);
}

/// The game waits. Either it has been told what it waits for, or it is told now that something
/// has happened, and comes back here.
pub fn wait_on(regs: &mut Regs) {
    if take(*WANTED.get()) {
        let back = regs.r[LR];
        let state = *game::saved();
        game::set_state(regs, state);
        regs.r[PC] = back;
        return;
    }
    irq::turn_on();
    irq::wait();
}
