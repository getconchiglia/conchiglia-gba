//! Code from the part of a long game that does not stay in memory.
//!
//! It runs from copies of [`CHUNK`] bytes, each of them loaded when the game first goes there,
//! and kept, since the game may return to it at any time. Within a copy everything is where the
//! code expects it. Whatever leads out of it must stop the processor, because something else is
//! there:
//!
//! - calls, and jumps with 32 bits, reach far. They are replaced with instructions that do not
//!   exist and that tell what was there. Once the other side is known, they become jumps again.
//! - what follows the last instruction, and short jumps, only reach the margins on both sides.
//!   There, instructions do not exist either, except shortly after the end: see [`MORE`].
//! - numbers that the code reads next to itself may be in the margins. Those are left there.
//! - the functions with which compilers choose one of many cases read a table after the call, and
//!   go as far as they like from there. They are replaced too: see [`Switch`].
//!
//! These copies only serve to run. Whoever reads the game as data gets the original.

use crate::patch;

pub const CHUNK: usize = 32 * 1024;
/// As far as an instruction reads next to itself.
pub const MARGIN: usize = 4 * 1024;
/// A copy with its margins.
pub const SLOT: usize = MARGIN + CHUNK + MARGIN;

/// What follows is counted in halves of a word, from the beginning of the first margin.
const START: usize = MARGIN / 2;
const END: usize = START + CHUNK / 2;
const ALL: usize = SLOT / 2;
/// Up to here, code with 16 bits simply goes on: functions may read what follows a call to them.
/// All that it reads and all its short jumps are still in the margin.
const MORE: usize = END + 512;

/// None of these exist, with 16 or with 32 bits.
const NOTHING: u16 = 0xDEFE;
const NOTHING_ARM: u32 = 0xE600_0010;
const CALL: u16 = 0xDE00;
pub const SWITCH: u16 = 0xDE40;
const BRANCH_ARM: u32 = 0x07F0_00F0;

/// How many numbers in a row may be read once their address is known.
const TABLE: isize = 8;

/// A bit for each word.
struct Words([u32; SLOT / 4 / 32]);

impl Words {
    const NONE: Self = Self([0; SLOT / 4 / 32]);

    fn add(&mut self, at: isize) {
        let word = usize::try_from(at / 2).ok();
        if let Some(word) = word.filter(|word| *word < SLOT / 4) {
            self.0[word / 32] |= 1 << (word % 32);
        }
    }
    fn add_table(&mut self, at: isize) {
        (0..TABLE).for_each(|i| self.add(at + i * 2));
    }
    fn has(&self, at: usize) -> bool {
        self.0[at / 64] >> (at / 2 % 32) & 1 != 0
    }
}

/// What is known about the words of a copy. It is too much for the stack.
pub struct Notes {
    /// What seems to read these may be a number itself. That is not enough for the first of them.
    read: Words,
    surely_read: Words,
    /// What begins at an address that the code works out. It only counts in the margins.
    tables: Words,
    /// These are not instructions.
    numbers: Words,
}

impl Notes {
    pub const NONE: Self = Self {
        read: Words::NONE,
        surely_read: Words::NONE,
        tables: Words::NONE,
        numbers: Words::NONE,
    };
}

/// Whether a [`Switch`] may begin with this. Nearly no other functions do.
pub fn is_switch(first: u16) -> bool {
    matches!(first, 0xB402 | 0xB403)
}

/// A function of the compiler, which reads the distance to one of many cases from the table that
/// follows the call, in the place that R0 tells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Switch {
    /// Of a number of the table, in bytes.
    pub size: u32,
    pub is_signed: bool,
}

impl Switch {
    pub const LEN: usize = 9;

    /// Whether this follows the first instruction of such a function, which saves registers.
    pub fn find(code: &[u16; Self::LEN]) -> Option<Self> {
        let (size, is_signed) = match code {
            [0x4671, 0x0849, 0x0049, 0x5609, 0x0049, 0x448E, 0xBC02, ..] => (1, true),
            [0x4671, 0x0849, 0x0049, 0x5C09, 0x0049, 0x448E, 0xBC02, ..] => (1, false),
            [
                0x4671,
                0x0849,
                0x0040,
                0x0049,
                0x5E09,
                0x0049,
                0x448E,
                0xBC03,
                _,
            ] => (2, true),
            [
                0x4671,
                0x0849,
                0x0040,
                0x0049,
                0x5A09,
                0x0049,
                0x448E,
                0xBC03,
                _,
            ] => (2, false),
            [
                0x4671,
                0x3102,
                0x0889,
                0x0080,
                0x0089,
                0x5808,
                0x1840,
                0x4686,
                0xBC03,
            ] => (4, true),
            _ => return None,
        };
        Some(Self { size, is_signed })
    }

    /// Where such a number is, if the function returns to `lr`.
    pub fn place(self, lr: u32, number: u32) -> u32 {
        self.table(lr).wrapping_add(number.wrapping_mul(self.size))
    }

    /// Where this number leads. The last bit tells whether the code there has 16 bits.
    pub fn target(self, lr: u32, value: u32) -> u32 {
        let distance = match self.size {
            1 if self.is_signed => (value as i8 as u32).wrapping_mul(2),
            1 => value as u8 as u32 * 2,
            2 if self.is_signed => (value as i16 as u32).wrapping_mul(2),
            2 => value as u16 as u32 * 2,
            // The function ends in a way that changes nothing about the bits.
            _ => return self.table(lr).wrapping_add(value) | 1,
        };
        lr.wrapping_add(distance) | 1
    }

    fn table(self, lr: u32) -> u32 {
        if self.size == 4 {
            ((lr & !1) + 2) & !3
        } else {
            lr & !1
        }
    }
}

fn word(halves: &[u16], at: usize) -> u32 {
    u32::from(halves[at]) | u32::from(halves[at + 1]) << 16
}

fn set_word(halves: &mut [u16], at: usize, value: u32) {
    halves[at] = value as u16;
    halves[at + 1] = (value >> 16) as u16;
}

fn is_always(op: u32) -> bool {
    op >> 28 == 14
}

/// What the two halves of a call say: how many bytes after the end of the call, less 4, it goes.
fn distance(first: u32, second: u32) -> i32 {
    let far = (first << 21) as i32 >> 9;
    far + (second as i32 & 0x7FF) * 2
}

/// The call that is hidden behind these two halves, if there is one.
pub fn call(first: u16, second: u16) -> Option<i32> {
    let is_call = first & 0xFFC0 == CALL;
    let bits = u32::from(first & 0x3F) << 16 | u32::from(second);
    is_call.then(|| distance(bits >> 11, bits))
}

/// A call over this distance, if it is not too far.
pub fn encode_call(distance: i32) -> Option<[u16; 2]> {
    const REACH: i32 = 1 << 22;
    let bits = distance >> 1;
    let is_near = (-REACH..REACH).contains(&distance);
    is_near.then_some([
        0xF000 | (bits >> 11 & 0x7FF) as u16,
        0xF800 | (bits & 0x7FF) as u16,
    ])
}

/// Whether a jump with 32 bits is hidden here. What it was is in the game.
pub fn is_branch(op: u32) -> bool {
    op & 0x0FFF_FFFF == BRANCH_ARM
}

/// How many bytes after itself, less 8, this jump goes.
pub fn branch(op: u32) -> i32 {
    (op << 8) as i32 >> 6
}

/// The same jump over another distance. Nothing in memory is too far.
pub fn encode_branch(op: u32, distance: i32) -> u32 {
    op & 0xFF00_0000 | (distance >> 2) as u32 & 0xFF_FFFF
}

/// How far after itself, less 8, an instruction with 32 bits reads, and whether it only works out
/// the address.
fn reads_arm(op: u32) -> Option<(i32, bool)> {
    // Nearly all others end here.
    if op & 0x000F_0000 != 0x000F_0000 || op >> 28 == 15 {
        return None;
    }
    let is_table = matches!(op & 0x0FFF_0000, 0x028F_0000 | 0x024F_0000);
    let distance = if op & 0x0F5F_0000 == 0x051F_0000 {
        op & 0xFFF
    } else if op & 0x0F5F_0090 == 0x015F_0090 && op & 0x60 != 0 {
        op >> 4 & 0xF0 | op & 15
    } else if is_table {
        (op & 0xFF).rotate_right(op >> 7 & 30).min(SLOT as u32)
    } else if op & 0x0FFF_FFF0 == 0x079F_F100 {
        // ldr pc, [pc, rX, lsl #2]: a table of cases.
        return Some((0, true));
    } else {
        return None;
    };
    let distance = distance as i32;
    let is_after = op & 1 << 23 != 0 || op & 0x0FFF_0000 == 0x028F_0000;
    Some((if is_after { distance } else { -distance }, is_table))
}

/// Whether the code never goes on after this instruction with 32 bits.
fn is_end_arm(op: u32) -> bool {
    is_always(op)
        && (op & 0x0F00_0000 == 0x0A00_0000
            || op & 0x0FFF_FFF0 == 0x012F_FF10
            || op & 0x0FFF_FFF0 == 0x01A0_F000
            || op & 0x0E10_8000 == 0x0810_8000
            || op & 0x0C10_F000 == 0x0410_F000)
}

/// Whether the code never goes on after what is before this place.
fn is_after_end(halves: &[u16], numbers: &Words, at: usize) -> bool {
    let is_end = |half: u16| match half >> 8 {
        0xBD => true,
        // Nearly all instructions with 32 bits look like this jump too.
        0xE0..=0xE7 => !is_arm(halves, numbers, at - 2),
        _ => matches!(half & 0xFF87, 0x4687 | 0x4700),
    };
    let last = halves[at - 1];
    let is_filler = matches!(last, 0 | 0x46C0);
    is_end(last) || is_filler && is_end(halves[at - 2]) || is_end_arm(word(halves, at - 2))
}

/// Whether a number looks like a call, or like a jump with 32 bits.
fn seems_to_jump(op: u32) -> bool {
    op & 0xF800_F800 == 0xF800_F000 || op >> 25 == 0b111_0101
}

/// What the code reads next to itself, and what of that is certainly a number, not an instruction:
/// numbers follow each other, or something after which the code does not go on. Since they come
/// after what reads them, they are known before anyone takes them for instructions.
fn find_numbers(halves: &[u16], notes: &mut Notes) {
    *notes = Notes::NONE;
    let Notes {
        read,
        surely_read,
        tables,
        numbers,
    } = notes;
    for at in (2..ALL - 2).step_by(2) {
        let op = word(halves, at);
        let is_number = if numbers.has(at - 2) {
            // Not all that reads them is easy to find. This matters if it looks like a jump.
            read.has(at) || read.has(at + 2) && seems_to_jump(op)
        } else {
            surely_read.has(at) && is_after_end(halves, numbers, at)
        };
        if is_number {
            numbers.add(at as isize);
        }
        for at in [at, at + 1] {
            let half = halves[at];
            let from = (((at + 2) & !1) + usize::from(half & 0xFF) * 2) as isize;
            match half >> 11 {
                0b01001 => {
                    read.add(from);
                    if !is_number {
                        surely_read.add(from);
                    }
                }
                0b10100 if !is_number => tables.add_table(from),
                _ => {}
            }
        }
        let Some((distance, is_table)) = reads_arm(op).filter(|_| !is_number) else {
            continue;
        };
        let from = at as isize + 4 + distance as isize / 2;
        let is_sure = is_always(op)
            || is_arm(halves, numbers, at)
            || (2..ALL as isize).contains(&from)
                && is_end_arm(word(halves, (from as usize & !1) - 2));
        if is_sure && is_table {
            tables.add_table(from);
        } else if is_sure {
            read.add(from);
            surely_read.add(from);
        }
    }
}

/// How many of the instructions around this place there are, taken as if they had 32 bits, and
/// how many of them are always carried out. Most of them are, if they have 32 bits. With 16 bits,
/// only jumps look like that, and most of those go backwards.
fn look_around(halves: &[u16], numbers: &Words, at: usize) -> (usize, usize) {
    let (mut count, mut always) = (0, 0);
    let mut look = |at: usize| {
        let is_code = at < ALL && !numbers.has(at);
        if is_code && halves[at + 1] >> 8 != 0xE7 {
            count += 1;
            always += usize::from(is_always(word(halves, at)));
        }
        is_code
    };
    look(at);
    let _ = (1..5).all(|i| at >= i * 2 && look(at - i * 2));
    let _ = (1..5).all(|i| look(at + i * 2));
    (count, always)
}

fn is_arm(halves: &[u16], numbers: &Words, at: usize) -> bool {
    let (count, always) = look_around(halves, numbers, at);
    count > 2 && always * 4 >= count * 3
}

/// Hides the calls, the jumps and the functions that lead out of the copy.
fn hide(halves: &mut [u16], numbers: &Words) {
    /// What the linker writes where code with 16 bits goes to code with 32: bx pc, nop.
    const BRIDGE: u32 = 0x46C0_4778;
    let is_inside = |to: isize| (START as isize..END as isize).contains(&to);
    for at in (START..END).step_by(2) {
        let op = word(halves, at);
        if op & 0x0E00_0000 != 0x0A00_0000 || op >> 28 == 15 || numbers.has(at) {
            continue;
        }
        let to = at as isize + 4 + branch(op) as isize / 2;
        let leads_out = if is_always(op) {
            // With 16 bits, there is nothing like this, but there are numbers.
            let (count, always) = look_around(halves, numbers, at);
            !is_inside(to) && (always * 2 >= count || word(halves, at - 2) == BRIDGE)
        } else {
            // These may stay if they only reach the margins.
            !(0..ALL as isize).contains(&to) && is_arm(halves, numbers, at)
        };
        if leads_out {
            set_word(halves, at, op & 0xF000_0000 | BRANCH_ARM);
        }
    }
    let mut at = START;
    while at < END {
        let (first, second) = (halves[at], halves[at + 1]);
        at += 1;
        if is_switch(first) {
            let rest = halves[at..].first_chunk();
            if rest.is_some_and(|rest| Switch::find(rest).is_some()) {
                halves[at - 1] = SWITCH;
            }
        }
        if first >> 11 != 0b11110 || second >> 11 != 0b11111 {
            continue;
        }
        let to = at as isize + 1 + distance(first.into(), second.into()) as isize / 2;
        if (!is_inside(to) || at == END) && !(numbers.has(at - 1) && numbers.has(at)) {
            let bits = u32::from(first & 0x7FF) << 11 | u32::from(second & 0x7FF);
            halves[at - 1] = CALL | (bits >> 16) as u16;
            halves[at] = bits as u16;
        }
        at += 1;
    }
}

/// Makes a copy ready to run. It begins with the margin before the chunk.
pub fn prepare(words: &mut [u32], notes: &mut Notes) {
    patch::mark(words);
    // SAFETY: any half of a word is a number.
    let (_, halves, _) = unsafe { words.align_to_mut::<u16>() };
    assert_eq!(halves.len(), ALL);
    find_numbers(halves, notes);
    let numbers = &notes.numbers;
    hide(halves, numbers);
    // If half of the last call is on the other side, it is hidden there.
    let split = call(halves[END - 1], halves[END]).map(|_| halves[END]);
    // Backwards, because whatever tells what is here comes after it, or stays.
    for at in (0..ALL).step_by(2).rev() {
        if (START..END).contains(&at) || numbers.has(at) {
            continue;
        }
        let is_arm = is_arm(halves, numbers, at);
        if !is_arm && (END..MORE).contains(&at) {
            for at in [at + 1, at] {
                let next = halves[at + 1];
                if halves[at] >> 11 == 0b11110 && (next >> 11 == 0b11111 || next == NOTHING) {
                    halves[at] = NOTHING;
                }
            }
        } else if !notes.read.has(at) && !notes.tables.has(at) {
            let nothing = u32::from(NOTHING) * 0x1_0001;
            set_word(halves, at, if is_arm { NOTHING_ARM } else { nothing });
        }
    }
    if let Some(half) = split {
        halves[END] = half;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOP: u16 = 0x46C0;

    fn prepared(change: impl FnOnce(&mut [u16])) -> Vec<u16> {
        let mut halves = vec![NOP; ALL];
        change(&mut halves);
        let mut words: Vec<u32> = (0..ALL).step_by(2).map(|at| word(&halves, at)).collect();
        let mut notes = Notes::NONE;
        prepare(&mut words, &mut notes);
        words
            .iter()
            .flat_map(|word| [*word as u16, (word >> 16) as u16])
            .collect()
    }

    /// Where a call at this place goes, in halves, whether it is hidden or not.
    fn target(halves: &[u16], at: usize) -> (bool, isize) {
        let [first, second] = [halves[at], halves[at + 1]];
        let hidden = call(first, second);
        let distance = hidden.unwrap_or_else(|| distance(first.into(), second.into()));
        (hidden.is_some(), at as isize + 2 + distance as isize / 2)
    }

    #[test]
    fn calls_have_distances() {
        for distance in [0, 2, -2, 4094, 4096, -4096, 0x3F_FFFE, -0x40_0000, 123_456] {
            let [first, second] = encode_call(distance).unwrap();
            assert_eq!((first >> 11, second >> 11), (0b11110, 0b11111));
            assert_eq!(super::distance(first.into(), second.into()), distance);
        }
        assert_eq!(encode_call(0x40_0000), None);
        assert_eq!(encode_call(-0x40_0002), None);
        // As the assembler writes them.
        assert_eq!(encode_call(-4), Some([0xF7FF, 0xFFFE]));
        for (op, distance) in [
            (0xEAFF_FFFE, -8),
            (0xEB00_0010, 64),
            (0x0A80_0000, -0x200_0000),
        ] {
            assert_eq!(branch(op), distance);
            assert_eq!(encode_branch(op, distance), op);
        }
    }

    #[test]
    fn hides_only_what_leads_out() {
        let far = |at: usize, to: isize| encode_call((to - at as isize - 2) as i32 * 2).unwrap();
        let calls = [
            (START, START as isize - 1, true),
            (START + 10, START as isize, false),
            (START + 13, END as isize - 1, false),
            (START + 101, END as isize, true),
            (END - 2, END as isize + 1_000_000, true),
            (END - 9, -1_000_000, true),
        ];
        let halves = prepared(|halves| {
            for (at, to, _) in calls {
                halves[at..at + 2].copy_from_slice(&far(at, to));
            }
        });
        for (at, to, is_hidden) in calls {
            assert_eq!(target(&halves, at), (is_hidden, to), "{at}");
        }
        // One that is half inside, wherever it goes.
        let halves = prepared(|halves| {
            halves[END - 1..=END].copy_from_slice(&far(END - 1, START as isize + 8));
        });
        assert_eq!(target(&halves, END - 1), (true, START as isize + 8));
        // After the end, they only stop, also where nothing follows.
        for at in [END, END + 1, MORE - 2, MORE - 1] {
            let halves = prepared(|halves| {
                halves[at..at + 2].copy_from_slice(&far(at, START as isize + 8));
            });
            assert_eq!(halves[at], NOTHING);
        }
    }

    #[test]
    fn the_margins_stop() {
        let halves = prepared(|_| ());
        assert!(halves[..START].iter().all(|half| *half == NOTHING));
        assert!(halves[START..MORE].iter().all(|half| *half == NOP));
        assert!(halves[MORE..].iter().all(|half| *half == NOTHING));
        // With 32 bits: mov r0, r0
        let halves = prepared(fill_arm);
        assert!(
            (0..START)
                .step_by(2)
                .all(|at| word(&halves, at) == NOTHING_ARM)
        );
        assert!(
            (END..ALL)
                .step_by(2)
                .all(|at| word(&halves, at) == NOTHING_ARM)
        );
        assert_eq!(patch::decode(NOTHING_ARM), None);
        assert_eq!(patch::decode(BRANCH_ARM | 14 << 28), None);
        assert!(!is_branch(NOTHING_ARM));
    }

    fn fill_arm(halves: &mut [u16]) {
        (0..ALL)
            .step_by(2)
            .for_each(|at| set_word(halves, at, 0xE1A0_0000));
    }

    /// Something that is no instruction that matters.
    fn number(at: usize) -> u32 {
        at as u32 / 2 * 0x1_0001
    }

    fn kept(halves: &[u16], range: core::ops::Range<usize>) -> Vec<usize> {
        range
            .step_by(2)
            .filter(|at| word(halves, *at) == number(*at))
            .collect()
    }

    #[test]
    fn numbers_stay() {
        let halves = prepared(|halves| {
            (MORE..ALL)
                .step_by(2)
                .for_each(|at| set_word(halves, at, number(at)));
            // ldr r1, [pc, #1020], from an address that is no multiple of 4, and one after the end
            halves[MORE - 507] = 0x49FF;
            halves[MORE - 4] = 0x4801;
            // add r2, pc, #40
            halves[MORE - 12] = 0xA200 | 10;
        });
        let mut wanted = vec![MORE, MORE + 4];
        wanted.extend((MORE + 10..MORE + 26).step_by(2));
        assert_eq!(kept(&halves, MORE..ALL), wanted);

        // With 32 bits, on both sides: ldr r0, [pc, #-16], ldrh r1, [pc, #0x24]
        let halves = prepared(|halves| {
            fill_arm(halves);
            set_word(halves, START - 4, number(START - 4));
            set_word(halves, START, 0xE51F_0010);
            set_word(halves, END - 2, 0xE1DF_12B4);
            set_word(halves, END + 20, number(END + 20));
        });
        assert_eq!(kept(&halves, 0..START), [START - 4]);
        assert_eq!(kept(&halves, END..ALL), [END + 20]);
    }

    #[test]
    fn numbers_are_not_calls() {
        let begin = |code: [u16; 4]| {
            let halves = prepared(|halves| halves[START..START + 4].copy_from_slice(&code));
            [halves[START + 2], halves[START + 3]]
        };
        // ldr r0, [pc, #0], bx lr, 0xFFFFF000
        assert_eq!(begin([0x4800, 0x4770, 0xF000, 0xFFFF]), [0xF000, 0xFFFF]);
        // The same with a jump of 32 bits.
        assert_eq!(begin([0x4800, 0x4770, 0x1234, 0xEB00]), [0x1234, 0xEB00]);
        // Nobody reads it, or it is in the middle of the code: it is a call.
        for code in [[NOP, 0x4770, 0xF100, 0xFFFF], [0x4800, NOP, 0xF100, 0xFFFF]] {
            let [first, second] = begin(code);
            assert!(call(first, second).is_some());
        }
        // The second of two numbers. The first one looks like something that reads the third.
        let halves = prepared(|halves| {
            let code = [0x4801, 0x4902, 0x4770, NOP, 0x4801, 0xF100, 0xF9FF, 0x1234];
            halves[START..START + 8].copy_from_slice(&code);
        });
        assert_eq!(halves[START + 5..START + 7], [0xF100, 0xF9FF]);
    }

    #[test]
    fn hides_long_jumps() {
        let to =
            |at: usize, to: isize, op: u32| encode_branch(op, (to - at as isize - 4) as i32 * 2);
        let far = ALL as isize + 100;
        let halves = prepared(|halves| {
            fill_arm(halves);
            set_word(halves, START + 4, to(START + 4, far, 0x1B00_0000));
            set_word(halves, START + 8, to(START + 8, END as isize, 0xEB00_0000));
            set_word(
                halves,
                START + 12,
                to(START + 12, START as isize, 0xEB00_0000),
            );
            set_word(
                halves,
                START + 16,
                to(START + 16, END as isize, 0x1A00_0000),
            );
        });
        assert_eq!(word(&halves, START + 4), 0x1000_0000 | BRANCH_ARM);
        assert!(is_branch(word(&halves, START + 4)));
        assert_eq!(word(&halves, START + 8), 0xE000_0000 | BRANCH_ARM);
        // These stay in the copy, or stop in the margin.
        let stays = to(START + 12, START as isize, 0xEB00_0000);
        assert_eq!(word(&halves, START + 12), stays);
        let stops = to(START + 16, END as isize, 0x1A00_0000);
        assert_eq!(word(&halves, START + 16), stops);
        // With 16 bits, the first of them means something else.
        let halves = prepared(|halves| {
            set_word(halves, START + 4, to(START + 4, far, 0x1B00_0000));
        });
        assert!(!is_branch(word(&halves, START + 4)));
    }

    #[test]
    fn cases_have_tables() {
        let unsigned_bytes = [
            0xB402, 0x4671, 0x0849, 0x0049, 0x5C09, 0x0049, 0x448E, 0xBC02, 0x4770, 0x46C0,
        ];
        let switch = Switch::find(unsigned_bytes[1..].first_chunk().unwrap()).unwrap();
        let halves = prepared(|halves| {
            halves[START + 5..START + 15].copy_from_slice(&unsigned_bytes);
        });
        assert_eq!(halves[START + 5], SWITCH);
        assert_eq!(halves[START + 6..START + 15], unsigned_bytes[1..]);
        assert!(call(SWITCH, 0).is_none());
        assert_eq!(switch.place(0x0900_0007, 3), 0x0900_0009);
        assert_eq!(switch.target(0x0900_0007, 0xFF), 0x0900_0205);

        let of = |size, is_signed| Switch { size, is_signed };
        assert_eq!(of(1, true).target(0x0900_0007, 0xFF), 0x0900_0005);
        assert_eq!(of(2, false).place(0x0900_0007, 3), 0x0900_000C);
        assert_eq!(of(2, false).target(0x0900_0007, 0xFFFF), 0x0902_0005);
        assert_eq!(of(2, true).target(0x0900_0007, 0xFFFF), 0x0900_0005);
        // The table begins at a multiple of 4.
        assert_eq!(of(4, true).place(0x0900_0007, 3), 0x0900_0014);
        assert_eq!(of(4, true).target(0x0900_0007, 0x101), 0x0900_0109);
        assert_eq!(of(4, true).target(0x0900_0005, 0xFFFF_FFF1), 0x08FF_FFF5);
        assert_eq!(Switch::find(&[0xB402; 9]), None);
    }
}
