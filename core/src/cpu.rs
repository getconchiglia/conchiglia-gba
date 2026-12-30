//! Carries out one instruction that reads or writes memory, in place of the processor.
//!
//! The game runs directly on the ARM9. When it touches a place that is not there, such as the
//! registers of the GBA, the processor stops at that instruction. [`arm`] and [`thumb`] do
//! what it would have done on the ARM7 of the GBA, where some corner cases are different.

/// The registers of the game. The last one is the address of the instruction.
#[repr(C)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Regs {
    pub r: [u32; 16],
    pub cpsr: u32,
}

pub const PC: usize = 15;
pub const LR: usize = 14;
pub const SP: usize = 13;
/// The processor reads instructions of 16 bits.
pub const THUMB: u32 = 1 << 5;
pub const IRQ_OFF: u32 = 1 << 7;
pub const CARRY: u32 = 1 << 29;

impl Regs {
    #[inline(always)]
    pub fn is_thumb(&self) -> bool {
        self.cpsr & THUMB != 0
    }

    #[inline(always)]
    fn get(&self, n: usize) -> u32 {
        // Everywhere, `n` comes from four bits at most.
        self.r[n & 15]
    }

    #[inline(always)]
    fn set(&mut self, n: usize, value: u32) {
        self.r[n & 15] = value;
    }
}

/// The memory of the GBA. The addresses of `read16` and `write16` are even, those of `read32`
/// and `write32` are multiples of four.
pub trait Bus {
    fn read8(&mut self, at: u32) -> u32;
    fn read16(&mut self, at: u32) -> u32;
    fn read32(&mut self, at: u32) -> u32;
    fn write8(&mut self, at: u32, value: u32);
    fn write16(&mut self, at: u32, value: u32);
    fn write32(&mut self, at: u32, value: u32);
}

/// What the ARM7 finds where there is no memory: the instruction that it has read last, which is
/// two after the one at `at`. `read` returns 16 bits of the code.
pub fn prefetched(at: u32, is_thumb: bool, read: impl Fn(u32) -> u16) -> u32 {
    let half = |ahead| u32::from(read(at.wrapping_add(ahead)));
    if !is_thumb {
        return half(8) | half(10) << 16;
    }
    let last = half(4);
    // Only the small memory has 32 wires. The other half still holds what came before.
    let other = if at >> 24 == 3 { half(2) } else { last };
    if at & 2 == 0 {
        last | other << 16
    } else {
        other | last << 16
    }
}

#[inline(always)]
fn load32(bus: &mut impl Bus, at: u32) -> u32 {
    bus.read32(at & !3).rotate_right((at & 3) * 8)
}

#[inline(always)]
fn load16(bus: &mut impl Bus, at: u32) -> u32 {
    // At an odd address, the ARM7 turns what it reads.
    bus.read16(at & !1).rotate_right((at & 1) * 8)
}

#[inline(always)]
fn load_signed(bus: &mut impl Bus, at: u32, is_half: bool) -> u32 {
    if is_half && at & 1 == 0 {
        bus.read16(at) as i16 as u32
    } else {
        bus.read8(at) as i8 as u32
    }
}

/// Carries out an instruction of 16 bits. `false` if it does not touch memory.
#[inline(always)]
pub fn thumb(regs: &mut Regs, bus: &mut impl Bus, op: u32) -> bool {
    let low = |shift: u32| (op >> shift & 7) as usize;
    let small = op >> 6 & 31;
    let next = regs.r[PC].wrapping_add(2);
    match op >> 11 & 31 {
        // From the address after the instruction.
        0b01001 => {
            let at = (regs.r[PC].wrapping_add(4) & !3).wrapping_add((op & 0xFF) * 4);
            let value = bus.read32(at);
            regs.set(low(8), value);
        }
        0b01010 | 0b01011 => {
            let at = regs.get(low(3)).wrapping_add(regs.get(low(6)));
            let d = low(0);
            match op >> 9 & 7 {
                0 => bus.write32(at & !3, regs.get(d)),
                1 => bus.write16(at & !1, regs.get(d) & 0xFFFF),
                2 => bus.write8(at, regs.get(d) & 0xFF),
                3 => regs.set(d, load_signed(bus, at, false)),
                4 => regs.set(d, load32(bus, at)),
                5 => regs.set(d, load16(bus, at)),
                6 => regs.set(d, bus.read8(at)),
                _ => regs.set(d, load_signed(bus, at, true)),
            }
        }
        0b01100 => bus.write32(
            regs.get(low(3)).wrapping_add(small * 4) & !3,
            regs.get(low(0)),
        ),
        0b01101 => {
            let value = load32(bus, regs.get(low(3)).wrapping_add(small * 4));
            regs.set(low(0), value);
        }
        0b01110 => bus.write8(
            regs.get(low(3)).wrapping_add(small),
            regs.get(low(0)) & 0xFF,
        ),
        0b01111 => {
            let value = bus.read8(regs.get(low(3)).wrapping_add(small));
            regs.set(low(0), value);
        }
        0b10000 => bus.write16(
            regs.get(low(3)).wrapping_add(small * 2) & !1,
            regs.get(low(0)) & 0xFFFF,
        ),
        0b10001 => {
            let value = load16(bus, regs.get(low(3)).wrapping_add(small * 2));
            regs.set(low(0), value);
        }
        0b10010 => {
            let at = regs.r[SP].wrapping_add((op & 0xFF) * 4) & !3;
            bus.write32(at, regs.get(low(8)));
        }
        0b10011 => {
            let value = load32(bus, regs.r[SP].wrapping_add((op & 0xFF) * 4));
            regs.set(low(8), value);
        }
        0b10110 | 0b10111 if op & 0x0600 == 0x0400 => {
            let is_load = op & 0x0800 != 0;
            // The eighth register is that of the return address.
            let list = op & 0xFF | (op & 0x100) << if is_load { 7 } else { 6 };
            let len = list.count_ones() * 4;
            if is_load {
                let from = regs.r[SP];
                regs.r[SP] = from.wrapping_add(len);
                // Only from the last register, which goes on elsewhere.
                regs.r[PC] = next;
                load_many(regs, bus, list, from);
                regs.r[PC] &= !1;
                return true;
            }
            let from = regs.r[SP].wrapping_sub(len);
            store_many(regs, bus, list, from);
            regs.r[SP] = from;
        }
        0b11000 => {
            let (base, list) = (low(8), op & 0xFF);
            let from = regs.get(base);
            let end = from.wrapping_add(list.count_ones() * 4);
            // The first one is written before the base changes, the others after.
            let is_first = list.trailing_zeros() as usize == base;
            if !is_first {
                regs.set(base, end);
            }
            store_many(regs, bus, list, from);
            regs.set(base, end);
        }
        0b11001 => {
            let (base, list) = (low(8), op & 0xFF);
            let from = regs.get(base);
            regs.set(base, from.wrapping_add(list.count_ones() * 4));
            load_many(regs, bus, list, from);
        }
        _ => return false,
    }
    regs.r[PC] = next;
    true
}

/// The value at an address, if that is even enough.
macro_rules! even {
    ($bus:ident, $at:ident, $len:literal, $read:ident $(as $type:ty)?) => {
        if $at & ($len - 1) == 0 {
            $bus.$read($at) $(as $type)? as u32
        } else {
            return false;
        }
    };
}

/// Carries out an instruction of 16 bits that reads a single value, at an address that is a
/// multiple of its length: what the processor stops at most often. For all others it changes
/// nothing and returns `false`: they are for [`thumb`], which takes longer.
#[inline(always)]
pub fn load_thumb(regs: &mut Regs, bus: &mut impl Bus, op: u32) -> bool {
    let low = |shift: u32| (op >> shift & 7) as usize;
    let small = op >> 6 & 31;
    let base = regs.get(low(3));
    let value = match op >> 11 {
        0b01101 => {
            let at = base.wrapping_add(small * 4);
            even!(bus, at, 4, read32)
        }
        0b01111 => {
            let at = base.wrapping_add(small);
            even!(bus, at, 1, read8)
        }
        0b10001 => {
            let at = base.wrapping_add(small * 2);
            even!(bus, at, 2, read16)
        }
        0b01010 | 0b01011 => {
            let at = base.wrapping_add(regs.get(low(6)));
            match op >> 9 & 7 {
                3 => even!(bus, at, 1, read8 as i8),
                4 => even!(bus, at, 4, read32),
                5 => even!(bus, at, 2, read16),
                6 => even!(bus, at, 1, read8),
                7 => even!(bus, at, 2, read16 as i16),
                _ => return false,
            }
        }
        _ => return false,
    };
    regs.set(low(0), value);
    regs.r[PC] = regs.r[PC].wrapping_add(2);
    true
}

/// The same as [`load_thumb`] for instructions of 32 bits, whose condition is true.
#[inline(always)]
pub fn load_arm(regs: &mut Regs, bus: &mut impl Bus, op: u32) -> bool {
    let (n, d) = ((op >> 16 & 15) as usize, (op >> 12 & 15) as usize);
    // Only those that read, and neither jump nor count from the instruction.
    if op & 1 << 20 == 0 || d == PC || n == PC {
        return false;
    }
    let is_half = match op >> 25 & 7 {
        0b000 if op & 0x90 == 0x90 && op & 0x60 != 0 => true,
        0b010 => false,
        // A register, moved to the left if at all.
        0b011 if op & 0x70 == 0 => false,
        _ => return false,
    };
    let small = op & 1 << 22 != 0;
    let register = regs.get((op & 15) as usize);
    let offset = match (is_half, op & 1 << 25 != 0) {
        (true, _) if small => op >> 4 & 0xF0 | op & 0xF,
        (true, _) => register,
        (false, true) => register << (op >> 7 & 31),
        (false, false) => op & 0xFFF,
    };
    let base = regs.get(n);
    let end = if op & 1 << 23 != 0 {
        base.wrapping_add(offset)
    } else {
        base.wrapping_sub(offset)
    };
    let is_before = op & 1 << 24 != 0;
    let at = if is_before { end } else { base };
    let value = match (is_half, op >> 5 & 3) {
        (true, 1) => even!(bus, at, 2, read16),
        (true, 2) => even!(bus, at, 1, read8 as i8),
        (true, _) => even!(bus, at, 2, read16 as i16),
        (false, _) if small => even!(bus, at, 1, read8),
        (false, _) => even!(bus, at, 4, read32),
    };
    if op & 1 << 21 != 0 || !is_before {
        regs.set(n, end);
    }
    regs.set(d, value);
    regs.r[PC] = regs.r[PC].wrapping_add(4);
    true
}

#[inline(always)]
fn load_many(regs: &mut Regs, bus: &mut impl Bus, mut list: u32, mut at: u32) {
    while list != 0 {
        let n = list.trailing_zeros();
        let value = bus.read32(at & !3);
        regs.set(n as usize, value);
        at = at.wrapping_add(4);
        list &= list - 1;
    }
}

#[inline(always)]
fn store_many(regs: &Regs, bus: &mut impl Bus, mut list: u32, mut at: u32) {
    while list != 0 {
        let n = list.trailing_zeros() as usize;
        let ahead = if n == PC { 12 } else { 0 };
        bus.write32(at & !3, regs.get(n).wrapping_add(ahead));
        at = at.wrapping_add(4);
        list &= list - 1;
    }
}

/// Carries out an instruction of 32 bits, whose condition is true. `false` if it does not
/// touch memory.
#[inline(always)]
pub fn arm(regs: &mut Regs, bus: &mut impl Bus, op: u32) -> bool {
    let (n, d) = ((op >> 16 & 15) as usize, (op >> 12 & 15) as usize);
    let is_load = op & 1 << 20 != 0;
    let write_back = op & 1 << 21 != 0;
    let is_byte = op & 1 << 22 != 0;
    let is_up = op & 1 << 23 != 0;
    let is_before = op & 1 << 24 != 0;
    let next = regs.r[PC].wrapping_add(4);
    // What the instruction sees of the last register is two instructions ahead.
    let ahead = |regs: &Regs, n: usize| regs.get(n).wrapping_add(if n == PC { 8 } else { 0 });
    let moved = |base: u32, offset: u32| {
        if is_up {
            base.wrapping_add(offset)
        } else {
            base.wrapping_sub(offset)
        }
    };
    match op >> 25 & 7 {
        0b000 if op & 0x90 == 0x90 => {
            let kind = op >> 5 & 3;
            if kind == 0 {
                if op & 0x0FB0_0FF0 != 0x0100_0090 {
                    return false;
                }
                // It exchanges a register with the memory.
                let at = regs.get(n);
                let new = regs.get((op & 15) as usize);
                let old = if is_byte {
                    let old = bus.read8(at);
                    bus.write8(at, new & 0xFF);
                    old
                } else {
                    let old = load32(bus, at);
                    bus.write32(at & !3, new);
                    old
                };
                regs.set(d, old);
                regs.r[PC] = next;
                return true;
            }
            let offset = if is_byte {
                op >> 4 & 0xF0 | op & 0xF
            } else {
                regs.get((op & 15) as usize)
            };
            let base = ahead(regs, n);
            let end = moved(base, offset);
            let at = if is_before { end } else { base };
            let new_base = write_back || !is_before;
            if is_load {
                let value = match kind {
                    1 => load16(bus, at),
                    2 => load_signed(bus, at, false),
                    _ => load_signed(bus, at, true),
                };
                if new_base {
                    regs.set(n, end);
                }
                regs.r[PC] = next;
                regs.set(d, value);
            } else if kind == 1 {
                bus.write16(at & !1, regs.get(d) & 0xFFFF);
                if new_base {
                    regs.set(n, end);
                }
                regs.r[PC] = next;
            } else {
                return false;
            }
            true
        }
        kind @ (0b010 | 0b011) => {
            let offset = if kind == 0b010 {
                op & 0xFFF
            } else if op & 0x10 != 0 {
                return false;
            } else {
                shifted(regs, op)
            };
            let base = ahead(regs, n);
            let end = moved(base, offset);
            let at = if is_before { end } else { base };
            let new_base = write_back || !is_before;
            if is_load {
                let value = if is_byte {
                    bus.read8(at)
                } else {
                    load32(bus, at)
                };
                if new_base {
                    regs.set(n, end);
                }
                regs.r[PC] = next;
                regs.set(d, value);
                if d == PC {
                    regs.r[PC] &= !3;
                }
            } else {
                let value = regs.get(d).wrapping_add(if d == PC { 12 } else { 0 });
                if is_byte {
                    bus.write8(at, value & 0xFF);
                } else {
                    bus.write32(at & !3, value);
                }
                regs.r[PC] = next;
                if new_base {
                    regs.set(n, end);
                }
            }
            true
        }
        0b100 => {
            let list = op & 0xFFFF;
            let len = list.count_ones() * 4;
            let base = regs.get(n);
            let end = moved(base, len);
            // The lowest register is always at the lowest address.
            let lowest = if is_up { base } else { end };
            let from = lowest.wrapping_add(if is_before == is_up { 4 } else { 0 });
            if is_load {
                regs.r[PC] = next;
                if write_back {
                    regs.set(n, end);
                }
                load_many(regs, bus, list, from);
                if list & 1 << PC != 0 {
                    regs.r[PC] &= !3;
                }
            } else {
                let is_first = list.trailing_zeros() as usize == n;
                if write_back && !is_first {
                    regs.set(n, end);
                }
                store_many(regs, bus, list, from);
                regs.r[PC] = next;
                if write_back {
                    regs.set(n, end);
                }
            }
            true
        }
        _ => false,
    }
}

/// The last register of an instruction, moved by a fixed number of bits.
#[inline(always)]
fn shifted(regs: &Regs, op: u32) -> u32 {
    let value = regs.get((op & 15) as usize);
    let by = op >> 7 & 31;
    match (op >> 5 & 3, by) {
        (0, _) => value << by,
        (1, 0) => 0,
        (1, _) => value >> by,
        (2, 0) => (value as i32 >> 31) as u32,
        (2, _) => (value as i32 >> by) as u32,
        // Through the carry.
        (_, 0) => value >> 1 | (regs.cpsr & CARRY) << 2,
        (_, _) => value.rotate_right(by),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 256 bytes, over and over.
    struct Memory([u8; 256]);

    impl Memory {
        fn new() -> Self {
            Self(core::array::from_fn(|i| i as u8 ^ 0x80))
        }
        fn word(&self, at: usize) -> u32 {
            u32::from_le_bytes(self.0[at..at + 4].try_into().unwrap())
        }
    }

    impl Bus for Memory {
        fn read8(&mut self, at: u32) -> u32 {
            self.0[at as usize & 255].into()
        }
        fn read16(&mut self, at: u32) -> u32 {
            assert_eq!(at & 1, 0);
            self.read8(at) | self.read8(at + 1) << 8
        }
        fn read32(&mut self, at: u32) -> u32 {
            assert_eq!(at & 3, 0);
            self.read16(at) | self.read16(at + 2) << 16
        }
        fn write8(&mut self, at: u32, value: u32) {
            assert!(value < 0x100);
            self.0[at as usize & 255] = value as u8;
        }
        fn write16(&mut self, at: u32, value: u32) {
            assert!(value < 0x1_0000 && at & 1 == 0);
            self.write8(at, value & 0xFF);
            self.write8(at + 1, value >> 8);
        }
        fn write32(&mut self, at: u32, value: u32) {
            assert_eq!(at & 3, 0);
            self.write16(at, value & 0xFFFF);
            self.write16(at + 2, value >> 16);
        }
    }

    fn regs(set: &[(usize, u32)]) -> Regs {
        let mut regs = Regs::default();
        for (n, r) in regs.r.iter_mut().enumerate() {
            *r = 0x1111_1111 * n as u32;
        }
        regs.r[PC] = 0x1000;
        set.iter().for_each(|(n, value)| regs.r[*n] = *value);
        regs
    }

    /// Carries out `op`, and checks that only these registers change.
    #[track_caller]
    fn check(op: u32, set: &[(usize, u32)], then: &[(usize, u32)]) -> Memory {
        let mut memory = Memory::new();
        let mut now = regs(set);
        let mut wanted = now.clone();
        let is_done = if op < 0x1_0000 {
            now.cpsr = THUMB;
            wanted.cpsr = THUMB;
            wanted.r[PC] += 2;
            thumb(&mut now, &mut memory, op)
        } else {
            wanted.r[PC] += 4;
            arm(&mut now, &mut memory, op)
        };
        assert!(is_done);
        then.iter().for_each(|(n, value)| wanted.r[*n] = *value);
        assert_eq!(now, wanted, "{op:08X}");
        memory
    }

    #[test]
    fn thumb_loads() {
        let base = &[(1, 0x20), (2, 4)];
        check(0x5888, base, &[(0, 0xA7A6_A5A4)]); // ldr r0, [r1, r2]
        check(0x5A88, base, &[(0, 0xA5A4)]); // ldrh
        check(0x5C88, base, &[(0, 0xA4)]); // ldrb
        check(0x5688, base, &[(0, 0xFFFF_FFA4)]); // ldrsb
        check(0x5E88, base, &[(0, 0xFFFF_A5A4)]); // ldrsh
        check(0x6848, base, &[(0, 0xA7A6_A5A4)]); // ldr r0, [r1, #4]
        check(0x7848, base, &[(0, 0xA1)]); // ldrb r0, [r1, #1]
        check(0x8848, base, &[(0, 0xA3A2)]); // ldrh r0, [r1, #2]
        check(0x9801, &[(SP, 0x40)], &[(0, 0xC7C6_C5C4)]); // ldr r0, [sp, #4]
        check(0x4801, &[(PC, 0x1002)], &[(0, 0x8B8A_8988), (PC, 0x1004)]); // ldr r0, [pc, #4]
    }

    /// Every instruction that they take has to do what it does otherwise.
    #[test]
    fn the_fast_way_is_the_same() {
        let mut taken = [0; 2];
        let mut random = 1_u32;
        let mut next = || {
            random ^= random << 13;
            random ^= random >> 17;
            random ^= random << 5;
            random.wrapping_mul(0x9E37_79BB) >> 3 ^ random
        };
        let mut compare = |op: u32, is_thumb: bool, next: &mut dyn FnMut() -> u32| {
            let mut fast = regs(&[]);
            fast.r[..PC].iter_mut().for_each(|r| *r = next() >> 8);
            fast.cpsr = if is_thumb { THUMB } else { 0 };
            let before = fast.clone();
            let mut slow = fast.clone();
            let is_done = if is_thumb {
                load_thumb(&mut fast, &mut Memory::new(), op)
            } else {
                load_arm(&mut fast, &mut Memory::new(), op)
            };
            if !is_done {
                assert_eq!(fast, before, "{op:08X} changed something");
                return;
            }
            taken[usize::from(is_thumb)] += 1;
            let memory = &mut Memory::new();
            assert!(if is_thumb {
                thumb(&mut slow, memory, op)
            } else {
                arm(&mut slow, memory, op)
            });
            assert_eq!(fast, slow, "{op:08X}");
        };
        for op in 0..0x1_0000 {
            (0..8).for_each(|_| compare(op, true, &mut next));
        }
        for _ in 0..1_000_000 {
            // Those that touch memory, always carried out.
            let op = next() & 0x0FFF_FFFF | 0xE000_0000;
            compare(op, false, &mut next);
        }
        assert!(taken.iter().all(|times| *times > 20_000), "{taken:?}");
    }

    #[test]
    fn odd_addresses_are_those_of_the_arm7() {
        let base = &[(1, 0x20), (2, 1)];
        check(0x5888, base, &[(0, 0xA0A3_A2A1)]); // ldr
        check(0x5A88, base, &[(0, 0xA000_00A1)]); // ldrh
        check(0x5E88, base, &[(0, 0xFFFF_FFA1)]); // ldrsh
        assert_eq!(check(0x5088, base, &[]).word(0x20), 0); // str
    }

    #[test]
    fn thumb_stores() {
        let base = &[(0, 0x0102_0304), (1, 0x20), (2, 4)];
        assert_eq!(check(0x5088, base, &[]).word(0x24), 0x0102_0304);
        assert_eq!(check(0x5288, base, &[]).word(0x24), 0xA7A6_0304);
        assert_eq!(check(0x5488, base, &[]).word(0x24), 0xA7A6_A504);
        assert_eq!(check(0x6048, base, &[]).word(0x24), 0x0102_0304);
        assert_eq!(check(0x7048, base, &[]).word(0x20), 0xA3A2_04A0);
        assert_eq!(check(0x8048, base, &[]).word(0x20), 0x0304_A1A0);
        let stack = &[(0, 7), (SP, 0x40)];
        assert_eq!(check(0x9001, stack, &[]).word(0x44), 7);
    }

    #[test]
    fn thumb_lists() {
        // push {r0, r2, lr}
        let memory = check(
            0xB505,
            &[(0, 1), (2, 2), (LR, 3), (SP, 0x40)],
            &[(SP, 0x34)],
        );
        assert_eq!([0x34, 0x38, 0x3C].map(|at| memory.word(at)), [1, 2, 3]);
        // pop {r1, pc} stays in the same state, unlike on the ARM9.
        check(
            0xBD02,
            &[(SP, 0x40)],
            &[(1, 0xC3C2_C1C0), (PC, 0xC7C6_C5C4), (SP, 0x48)],
        );
        // stmia r1!, {r0, r1, r2} writes the new base, since it is not the first.
        let memory = check(0xC107, &[(1, 0x40), (0, 5), (2, 6)], &[(1, 0x4C)]);
        assert_eq!([0x40, 0x44, 0x48].map(|at| memory.word(at)), [5, 0x4C, 6]);
        // stmia r0!, {r0, r1} writes the old one.
        let memory = check(0xC003, &[(0, 0x40), (1, 6)], &[(0, 0x48)]);
        assert_eq!([0x40, 0x44].map(|at| memory.word(at)), [0x40, 6]);
        check(0xC906, &[(1, 0x40)], &[(1, 0xC3C2_C1C0), (2, 0xC7C6_C5C4)]); // ldmia r1!, {r1, r2}
        check(0xC904, &[(1, 0x40)], &[(1, 0x44), (2, 0xC3C2_C1C0)]);
    }

    #[test]
    fn arm_words() {
        let base = &[(1, 0x20), (2, 4), (0, 9)];
        let word = 0xA7A6_A5A4;
        check(0xE591_0004, base, &[(0, word)]); // ldr r0, [r1, #4]
        check(0xE5B1_0004, base, &[(0, word), (1, 0x24)]); // ldr r0, [r1, #4]!
        check(0xE491_0004, base, &[(0, 0xA3A2_A1A0), (1, 0x24)]); // ldr r0, [r1], #4
        check(0xE791_0002, base, &[(0, word)]); // ldr r0, [r1, r2]
        check(0xE791_0082, base, &[(0, 0xABAA_A9A8)]); // ldr r0, [r1, r2, lsl #1]
        check(0xE711_0002, base, &[(0, 0x9F9E_9D9C)]); // ldr r0, [r1, -r2]
        check(0xE5D1_0005, base, &[(0, 0xA5)]); // ldrb r0, [r1, #5]
        check(0xE491_1004, base, &[(1, 0xA3A2_A1A0)]); // ldr r1, [r1], #4
        assert_eq!(check(0xE581_0004, base, &[]).word(0x24), 9); // str r0, [r1, #4]
        assert_eq!(check(0xE5C1_0004, base, &[]).word(0x24), 0xA7A6_A509);
        let memory = check(0xE521_0004, base, &[(1, 0x1C)]); // str r0, [r1, #-4]!
        assert_eq!(memory.word(0x1C), 9);
        assert_eq!(check(0xE581_F000, base, &[]).word(0x20), 0x100C); // str pc, [r1]
        // ldr pc, [r1] does not change the state.
        check(0xE591_F001, base, &[(PC, 0xA0A3_A2A0)]);
        check(0xE51F_0008, &[], &[(0, 0x8382_8180)]); // ldr r0, [pc, #-8]
    }

    #[test]
    fn arm_halves() {
        let base = &[(1, 0x20), (2, 2), (0, 0x9_0008)];
        check(0xE1D1_00B2, base, &[(0, 0xA3A2)]); // ldrh r0, [r1, #2]
        check(0xE191_00B2, base, &[(0, 0xA3A2)]); // ldrh r0, [r1, r2]
        check(0xE0D1_00B2, base, &[(0, 0xA1A0), (1, 0x22)]); // ldrh r0, [r1], #2
        check(0xE1D1_00D1, base, &[(0, 0xFFFF_FFA1)]); // ldrsb r0, [r1, #1]
        check(0xE1D1_00F2, base, &[(0, 0xFFFF_A3A2)]); // ldrsh r0, [r1, #2]
        assert_eq!(check(0xE1C1_00B2, base, &[]).word(0x20), 0x0008_A1A0); // strh
        let memory = check(0xE161_00B2, base, &[(1, 0x1E)]); // strh r0, [r1, #-2]!
        assert_eq!(memory.word(0x1C), 0x0008_9D9C);
        let memory = check(0xE101_0092, base, &[(0, 0xA3A2_A1A0)]); // swp r0, r2, [r1]
        assert_eq!(memory.word(0x20), 2);
        let memory = check(0xE141_0092, base, &[(0, 0xA0)]); // swpb
        assert_eq!(memory.word(0x20), 0xA3A2_A102);
    }

    #[test]
    fn arm_lists() {
        let base = &[(0, 0x40), (1, 1), (2, 2)];
        let words = |memory: &Memory, at: [usize; 2]| at.map(|at| memory.word(at));
        // stmia, stmib, stmdb with and without the new base, stmda
        assert_eq!(words(&check(0xE880_0006, base, &[]), [0x40, 0x44]), [1, 2]);
        assert_eq!(words(&check(0xE980_0006, base, &[]), [0x44, 0x48]), [1, 2]);
        assert_eq!(
            words(&check(0xE920_0006, base, &[(0, 0x38)]), [0x38, 0x3C]),
            [1, 2]
        );
        assert_eq!(words(&check(0xE800_0006, base, &[]), [0x3C, 0x40]), [1, 2]);
        let loaded = [(1, 0xC3C2_C1C0), (2, 0xC7C6_C5C4)];
        check(0xE890_0006, base, &loaded); // ldmia
        check(0xE8B0_0006, base, &[loaded[0], loaded[1], (0, 0x48)]);
        check(
            0xE930_0006,
            base,
            &[(1, 0xBBBA_B9B8), (2, 0xBFBE_BDBC), (0, 0x38)],
        );
        // A base that is also loaded keeps what was loaded.
        check(0xE8B0_0003, base, &[(0, 0xC3C2_C1C0), (1, 0xC7C6_C5C4)]);
        check(0xE890_8002, base, &[loaded[0], (PC, 0xC7C6_C5C4)]);
    }

    #[test]
    fn shifts() {
        let mut now = regs(&[(1, 0x8000_0010)]);
        for (op, value) in [
            (0x0000_0001, 0x8000_0010),
            (0x0000_0201, 0x100),
            (0x0000_0021, 0),
            (0x0000_0221, 0x0800_0001),
            (0x0000_0041, 0xFFFF_FFFF),
            (0x0000_0241, 0xF800_0001),
            (0x0000_0061, 0x4000_0008),
            (0x0000_0261, 0x0800_0001),
        ] {
            assert_eq!(shifted(&now, op), value, "{op:08X}");
        }
        now.cpsr = CARRY;
        assert_eq!(shifted(&now, 0x61), 0xC000_0008);
    }

    #[test]
    fn where_there_is_nothing_the_last_instruction_is() {
        // Each half of the code is its own place, without the kind of memory.
        let read = |at: u32| at as u16;
        for (at, is_thumb, value) in [
            (0x0800_0100, false, 0x010A_0108),
            (0x0300_0100, false, 0x010A_0108),
            (0x0800_0100, true, 0x0104_0104),
            (0x0800_0102, true, 0x0106_0106),
            (0x0200_0102, true, 0x0106_0106),
            (0x0300_0100, true, 0x0102_0104),
            (0x0300_0102, true, 0x0106_0104),
        ] {
            assert_eq!(prefetched(at, is_thumb, read), value, "{at:08X}");
        }
    }

    #[test]
    fn leaves_the_rest_alone() {
        let mut memory = Memory::new();
        // Additions, multiplications, branches, calls.
        for op in [0x1840, 0x4348, 0xD0FE, 0xDF05, 0x4770, 0xB081] {
            let mut now = regs(&[]);
            assert!(!thumb(&mut now, &mut memory, op), "{op:04X}");
            assert_eq!(now, regs(&[]));
        }
        for op in [0xE080_0001_u32, 0xE000_0291, 0xEAFF_FFFE, 0xEF05_0000] {
            let mut now = regs(&[]);
            assert!(!arm(&mut now, &mut memory, op), "{op:08X}");
            assert_eq!(now, regs(&[]));
        }
    }
}
