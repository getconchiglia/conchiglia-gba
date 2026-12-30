//! Marks the instructions that would do nothing, or something else, where the game runs.
//!
//! The hypervisor keeps the game in the user mode of the processor, so that it stops at
//! whatever is not allowed. A few instructions do not stop: those that read and write the mode
//! itself, which only exist with 32 bits. They are replaced with others that do not exist, on
//! which the processor stops too, and which tell what was there.

/// What was there. `saved` is the state that an interruption keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Read {
        to: usize,
        saved: bool,
    },
    Write {
        from: usize,
        fields: u32,
        saved: bool,
    },
    WriteValue {
        value: u32,
        fields: u32,
        saved: bool,
    },
}

const ALWAYS: u32 = 0xE;

fn condition(op: u32) -> u32 {
    op >> 28
}

fn is_mode(value: u32) -> bool {
    // User, fast interrupt, interrupt, supervisor, abort, undefined and system, never with
    // instructions of 16 bits.
    value & 0x20 == 0 && matches!(value & 0x1F, 0x10..=0x13 | 0x17 | 0x1B | 0x1F)
}

fn original(op: u32) -> Option<Op> {
    if condition(op) == 15 {
        return None;
    }
    let saved = op & 1 << 22 != 0;
    let fields = op >> 16 & 15;
    // Those that games write: the control bits, alone, with the flags or with everything. The
    // flags alone need no help.
    let is_known = matches!(fields, 1 | 9 | 15) || saved && fields != 0;
    if op & 0x0FBF_0FFF == 0x010F_0000 {
        let to = (op >> 12 & 15) as usize;
        (to != 15).then_some(Op::Read { to, saved })
    } else if op & 0x0FB0_FFF0 == 0x0120_F000 && is_known {
        let from = (op & 15) as usize;
        (from != 15).then_some(Op::Write {
            from,
            fields,
            saved,
        })
    } else if op & 0x0FB0_FF00 == 0x0320_F000 && is_known && is_mode(op & 0xFF) {
        let value = op & 0xFF;
        Some(Op::WriteValue {
            value,
            fields,
            saved,
        })
    } else {
        None
    }
}

fn encode(op: Op, condition: u32) -> u32 {
    let flag = |saved: bool| u32::from(saved) << 12;
    let bits = match op {
        Op::Read { to, saved } => 1 << 13 | flag(saved) | to as u32,
        Op::Write {
            from,
            fields,
            saved,
        } => 2 << 13 | flag(saved) | fields << 8 | from as u32,
        Op::WriteValue {
            value,
            fields,
            saved,
        } => 3 << 13 | flag(saved) | fields << 8 | value,
    };
    condition << 28 | 0x07F0_00F0 | (bits & 0xFFF0) << 4 | bits & 15
}

/// What an instruction on which the processor has stopped stands for.
#[inline]
pub fn decode(op: u32) -> Option<Op> {
    if op & 0x0FF0_00F0 != 0x07F0_00F0 {
        return None;
    }
    let bits = op >> 4 & 0xFFF0 | op & 15;
    let saved = bits & 1 << 12 != 0;
    let (register, fields) = ((bits & 15) as usize, bits >> 8 & 15);
    match bits >> 13 {
        1 => Some(Op::Read {
            to: register,
            saved,
        }),
        2 => Some(Op::Write {
            from: register,
            fields,
            saved,
        }),
        3 => Some(Op::WriteValue {
            value: bits & 0xFF,
            fields,
            saved,
        }),
        _ => None,
    }
}

/// Marks them in the memory of a game. Pictures and sounds are not told apart from code, so
/// what is around has to look like instructions too. Returns how many there were.
pub fn mark(words: &mut [u32]) -> usize {
    let mut count = 0;
    let is_code = |word: u32| condition(word) == ALWAYS;
    for at in 1..words.len().saturating_sub(1) {
        let word = words[at];
        // Nearly all others end here.
        if word & 0x0D90_0000 != 0x0100_0000 {
            continue;
        }
        if let Some(op) = original(word)
            && is_code(words[at + 1])
            && is_code(words[at - 1])
        {
            words[at] = encode(op, condition(word));
            count += 1;
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOV: u32 = 0xE3A0_0012;

    fn marked(op: u32) -> Option<Op> {
        let mut words = [MOV, op, MOV];
        let count = mark(&mut words);
        assert_eq!([words[0], words[2]], [MOV; 2]);
        assert_eq!(count, usize::from(words[1] != op));
        assert_eq!(words[1] >> 28, op >> 28);
        (count == 1).then(|| decode(words[1]).unwrap())
    }

    #[test]
    fn knows_what_was_there() {
        let read = |to, saved| Some(Op::Read { to, saved });
        assert_eq!(marked(0xE10F_0000), read(0, false)); // mrs r0, cpsr
        assert_eq!(marked(0xE14F_3000), read(3, true)); // mrs r3, spsr
        assert_eq!(marked(0x110F_E000), read(14, false)); // mrsne lr, cpsr
        let write = |from, fields, saved| {
            Some(Op::Write {
                from,
                fields,
                saved,
            })
        };
        assert_eq!(marked(0xE129_F000), write(0, 9, false)); // msr cpsr_fc, r0
        assert_eq!(marked(0xE121_F003), write(3, 1, false)); // msr cpsr_c, r3
        assert_eq!(marked(0xE169_F00C), write(12, 9, true)); // msr spsr_fc, ip
        let value = Op::WriteValue {
            value: 0xDF,
            fields: 1,
            saved: false,
        };
        assert_eq!(marked(0xE321_F0DF), Some(value)); // msr cpsr_c, #0xdf
    }

    #[test]
    fn leaves_the_rest_alone() {
        for op in [
            0xE128_F000, // msr cpsr_f, r0 works as it is
            0xE328_F102, // msr cpsr_f, #0x80000000
            0xE12F_FF1E, // bx lr
            0xE102_0091, // swp
            0xE321_F0FF, // no such mode
            0xF10F_0000,
            0xE10F_F000,
            0,
            u32::MAX,
        ] {
            assert_eq!(marked(op), None, "{op:08X}");
        }
        // The same number in a picture.
        let mut words = [0x1234_5678, 0xE10F_0000, MOV, 0xE10F_0000, 0];
        assert_eq!(mark(&mut words), 0);
        assert_eq!(mark(&mut [0xE10F_0000]), 0);
        assert_eq!(mark(&mut []), 0);
        assert_eq!(decode(0xE7F0_00F0), None);
        assert_eq!(decode(0xE129_F000), None);
    }
}
