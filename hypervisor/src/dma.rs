//! Copies memory for the game. It waits meanwhile, as on the GBA.

use crate::hardware::{copy, fill, forget_code, read16, read32, write16, write32};
use crate::memory::{Memory, is_work, span};
use crate::{Global, audio, io, irq, saves};
use gba_core::cpu::Bus;

const ON: u16 = 1 << 15;
const INTERRUPT: u16 = 1 << 14;
const WORDS: u16 = 1 << 10;
const REPEATS: u16 = 1 << 9;

const AT_ONCE: u16 = 0;
const AT_PICTURE_END: u16 = 1;
const AT_LINE_END: u16 = 2;

/// How an address changes after each piece.
const UP: u16 = 0;
const DOWN: u16 = 1;
const FIXED: u16 = 2;
/// Up, and back to the beginning each time.
const RELOADS: u16 = 3;

#[derive(Clone, Copy)]
struct Channel {
    from: u32,
    to: u32,
    control: u16,
}

#[unsafe(link_section = ".dtcm")]
static CHANNELS: Global<[Channel; 4]> = Global::new(
    [Channel {
        from: 0,
        to: 0,
        control: 0,
    }; 4],
);

fn timing(control: u16) -> u16 {
    control >> 12 & 3
}

fn is_waiting(number: usize, when: u16) -> bool {
    let control = CHANNELS.get()[number].control;
    control & ON != 0 && timing(control) == when
}

pub fn wants_lines() -> bool {
    (0..4).any(|number| is_waiting(number, AT_LINE_END))
}

/// The game writes the register that starts a channel.
pub fn control(number: usize, value: u16) {
    let channel = &mut CHANNELS.get()[number];
    let was_on = channel.control & ON != 0;
    let had_lines = wants_lines();
    channel.control = value;
    if value & ON != 0 && !was_on {
        let first = 0xB0 + number * 12;
        channel.from = io::written32(first)
            & if number == 0 {
                0x07FF_FFFF
            } else {
                0x0FFF_FFFF
            };
        channel.to = io::written32(first + 4)
            & if number == 3 {
                0x0FFF_FFFF
            } else {
                0x07FF_FFFF
            };
        if timing(value) == AT_ONCE {
            along(channel.from, channel.to, || run(number));
        }
    }
    if matches!(number, 1 | 2) {
        let channel = CHANNELS.get()[number];
        let is_sound = channel.control & ON != 0 && timing(channel.control) == 3;
        let feed = is_sound.then_some(channel.from);
        // Changing something else while it goes on does not begin it again.
        if feed.is_none() || !was_on {
            let interrupts = channel.control & INTERRUPT != 0;
            audio::feed(number - 1, channel.to >> 2 & 1, feed, interrupts);
        }
    }
    if had_lines != wants_lines() {
        irq::choose();
    }
}

pub fn on_picture_end() {
    for number in 0..4 {
        if is_waiting(number, AT_PICTURE_END) {
            run(number);
        }
    }
}

#[inline(always)]
pub fn on_line_end() {
    for number in 0..4 {
        if is_waiting(number, AT_LINE_END) {
            run(number);
        }
    }
}

#[unsafe(link_section = ".itcm")]
#[inline(never)]
fn run(number: usize) {
    let first = 0xB0 + number * 12;
    let Channel { from, to, control } = CHANNELS.get()[number];
    let max = if number == 3 { 0x1_0000 } else { 0x4000 };
    let count = u32::from(io::written(first + 8)) & (max - 1);
    let count = if count == 0 { max } else { count };
    let up = |how: u16| if how == RELOADS { UP } else { how };
    let (from_how, to_how) = (up(control >> 7 & 3), control >> 5 & 3);
    let is_words = control & WORDS != 0;

    if number == 3 && saves::is_eeprom(to) {
        let mut at = from;
        saves::send(count, || {
            let bit = Memory.read16(at & !1);
            at = at.wrapping_add(2);
            bit
        });
    } else if number == 3 && saves::is_eeprom(from) {
        for i in 0..count {
            Memory.write16(to.wrapping_add(i * 2) & !1, saves::receive(i));
        }
    } else {
        transfer(from, to, count, is_words, from_how, up(to_how));
    }

    let len = count * if is_words { 4 } else { 2 };
    let moved = |at: u32, how: u16| match how {
        UP => at.wrapping_add(len),
        DOWN => at.wrapping_sub(len),
        _ => at,
    };
    let channel = &mut CHANNELS.get()[number];
    channel.from = moved(from, from_how);
    channel.to = moved(to, to_how);
    if control & REPEATS == 0 || timing(control) == AT_ONCE {
        channel.control &= !ON;
        io::keep(first + 10, channel.control);
        if timing(control) == AT_LINE_END {
            irq::choose();
        }
    }
    if control & INTERRUPT != 0 {
        irq::raise(irq::DMA << number);
    }
}

/// Carries out a copy between these addresses while the sound and the picture go on. Those use
/// the registers too, so nothing may come while registers are copied.
pub fn along(from: u32, to: u32, copy: impl FnOnce()) {
    if matches!(to >> 24, 2 | 3 | 5..=7) && from >> 24 != 4 {
        irq::with_interrupts(copy);
    } else {
        copy();
    }
}

/// Copies `count` words or halves, from the first to the last.
#[unsafe(link_section = ".itcm")]
pub fn transfer(from: u32, to: u32, count: u32, is_words: bool, from_how: u16, to_how: u16) {
    let unit = if is_words { 4 } else { 2 };
    let (mut from, mut to) = (from & !(unit - 1), to & !(unit - 1));
    let mut left = (count * unit) as usize;
    let (first, whole) = (to, left);

    // Most of them go from the beginning to the end of a part of the memory.
    while left > 0 && to_how == UP && (from_how == UP || from_how == FIXED) {
        let Some((target, room)) = span(to, true) else {
            break;
        };
        let len = if from_how == UP {
            let Some((source, more)) = span(from, false) else {
                break;
            };
            let len = left.min(room).min(more);
            copy_piece(source, target, len, is_words);
            len
        } else {
            let len = left.min(room);
            let value = if is_words {
                Memory.read32(from)
            } else {
                Memory.read16(from) * 0x1_0001
            };
            fill_piece(target, value, len);
            len
        };
        if from_how == UP {
            from = from.wrapping_add(len as u32);
        }
        to = to.wrapping_add(len as u32);
        left -= len;
    }

    let step = |how: u16| match how {
        UP => unit,
        DOWN => unit.wrapping_neg(),
        _ => 0,
    };
    for _ in 0..left / unit as usize {
        if is_words {
            let value = Memory.read32(from);
            Memory.write32(to, value);
        } else {
            let value = Memory.read16(from);
            Memory.write16(to, value);
        }
        from = from.wrapping_add(step(from_how));
        to = to.wrapping_add(step(to_how));
    }
    if is_work(first) && whole > 0 {
        // It may have been code.
        forget_code();
    }
}

#[inline(always)]
fn copy_piece(mut from: usize, mut to: usize, mut len: usize, is_words: bool) {
    // A copy into what comes just after repeats it, one word after the other.
    let is_apart = to <= from || to >= from + len;
    if is_words && !is_apart && to - from < 64 {
        for i in (0..len).step_by(4) {
            write32(to + i, read32(from + i));
        }
        return;
    }
    // Halves can go in pairs if both begin at the same half, and do not overlap.
    if !is_words && (from ^ to) & 2 != 0 || !is_words && !is_apart {
        for i in (0..len).step_by(2) {
            write16(to + i, read16(from + i));
        }
        return;
    }
    if from & 2 != 0 && len >= 2 {
        write16(to, read16(from));
        (from, to, len) = (from + 2, to + 2, len - 2);
    }
    if len >= 4 {
        copy(from, to, len & !3);
    }
    if len & 2 != 0 {
        write16(to + len - 2, read16(from + len - 2));
    }
}

#[inline(always)]
fn fill_piece(mut to: usize, value: u32, mut len: usize) {
    if to & 2 != 0 && len >= 2 {
        write16(to, value as u16);
        (to, len) = (to + 2, len - 2);
    }
    if len >= 4 {
        fill(to, value, len & !3);
    }
    if len & 2 != 0 {
        write16(to + len - 2, value as u16);
    }
}
