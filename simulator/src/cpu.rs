//! The ARM946E-S: the instructions of ARMv5TE, with 32 and with 16 bits.
//!
//! When the memory refuses something, the register with the address keeps its value, whatever
//! the instruction does to it. The others that it reads are lost.

use crate::machine::{Kind, Machine, Refused};

const N: u32 = 1 << 31;
const Z: u32 = 1 << 30;
const C: u32 = 1 << 29;
const V: u32 = 1 << 28;
const IRQ_OFF: u32 = 1 << 7;
const THUMB: u32 = 1 << 5;
const USER: u32 = 0x10;

enum Trap {
    Memory,
    Unknown,
    Call,
}

impl From<Refused> for Trap {
    fn from(_: Refused) -> Self {
        Self::Memory
    }
}

type Done = Result<(), Trap>;

#[derive(Clone, Copy, Default)]
struct Bank {
    sp: u32,
    lr: u32,
    saved: u32,
}

pub struct Cpu {
    pub r: [u32; 16],
    pub cpsr: u32,
    banks: [Bank; 6],
    next: u32,
    pub machine: Machine,
    pub count: u64,
}

fn bank(mode: u32) -> usize {
    match mode & 0x1F {
        0x10 | 0x1F => 0,
        0x12 => 1,
        0x13 => 2,
        0x17 => 3,
        0x1B => 4,
        0x11 => 5,
        _ => panic!("mode {mode:x}"),
    }
}

impl Cpu {
    pub fn new(machine: Machine, start: u32) -> Self {
        Self {
            r: [0; 16],
            cpsr: 0xD3,
            banks: Default::default(),
            next: start,
            machine,
            count: 0,
        }
    }

    pub fn pc(&self) -> u32 {
        self.next
    }

    fn is_user(&self) -> bool {
        self.cpsr & 0x1F == USER
    }

    fn is_thumb(&self) -> bool {
        self.cpsr & THUMB != 0
    }

    fn set_cpsr(&mut self, value: u32) {
        let (from, to) = (bank(self.cpsr), bank(value));
        if from != to {
            (self.banks[from].sp, self.banks[from].lr) = (self.r[13], self.r[14]);
            (self.r[13], self.r[14]) = (self.banks[to].sp, self.banks[to].lr);
        }
        self.cpsr = value;
    }

    fn saved(&mut self) -> &mut u32 {
        &mut self.banks[bank(self.cpsr)].saved
    }

    fn except(&mut self, mode: u32, vector: u32, back: u32) {
        let before = self.cpsr;
        self.set_cpsr(before & !(0x1F | THUMB) | mode | IRQ_OFF);
        *self.saved() = before;
        self.r[14] = back;
        let first = if self.machine.control & 1 << 13 != 0 {
            0xFFFF_0000
        } else {
            0
        };
        self.next = first + vector;
    }

    /// Carries out one instruction.
    pub fn step(&mut self) {
        self.machine.pass(1);
        if self.machine.is_waiting {
            return;
        }
        if self.cpsr & IRQ_OFF == 0 && self.machine.is_interrupted() {
            self.except(0x12, 0x18, self.next + 4);
        }
        self.count += 1;
        let (pc, is_user) = (self.next, self.is_user());
        self.machine.pc = pc;
        let len = if self.is_thumb() { 2 } else { 4 };
        let Ok(op) = self.machine.read(pc, len as usize, is_user, Kind::Code) else {
            return self.except(0x17, 0x0C, pc + 4);
        };
        self.next = pc + len;
        self.r[15] = pc + 2 * len;
        let before = self.r;
        let result = if len == 2 {
            self.thumb(op)
        } else {
            self.arm(op)
        };
        match result {
            Ok(()) => {}
            Err(Trap::Memory) => {
                self.r = before;
                self.except(0x17, 0x10, pc + 8);
            }
            Err(Trap::Unknown) => self.except(0x1B, 0x04, pc + len),
            Err(Trap::Call) => self.except(0x13, 0x08, pc + len),
        }
    }

    fn jump(&mut self, to: u32) {
        self.next = to & if self.is_thumb() { !1 } else { !3 };
    }

    /// Bit 0 tells the kind of the instructions there.
    fn jump_and_change(&mut self, to: u32) {
        self.cpsr = self.cpsr & !THUMB | (to & 1) << 5;
        self.jump(to);
    }

    /// What was read from memory changes the kind too, unless this is turned off.
    fn jump_loaded(&mut self, to: u32) {
        if self.machine.control & 1 << 15 != 0 {
            self.jump(to);
        } else {
            self.jump_and_change(to);
        }
    }

    fn holds(&self, condition: u32) -> bool {
        let flag = |bit: u32| self.cpsr & bit != 0;
        let is_true = match condition >> 1 {
            0 => flag(Z),
            1 => flag(C),
            2 => flag(N),
            3 => flag(V),
            4 => flag(C) && !flag(Z),
            5 => flag(N) == flag(V),
            6 => !flag(Z) && flag(N) == flag(V),
            _ => return true,
        };
        is_true != (condition & 1 != 0)
    }

    fn flags(&mut self, value: u32, carry: bool, overflow: Option<bool>) {
        let mut flags = value & N | u32::from(value == 0) << 30 | u32::from(carry) << 29;
        flags |= overflow.map_or(self.cpsr & V, |is| u32::from(is) << 28);
        self.cpsr = self.cpsr & !(N | Z | C | V) | flags;
    }

    fn carry(&self) -> bool {
        self.cpsr & C != 0
    }

    fn add(&mut self, a: u32, b: u32, carry: bool, sets: bool) -> u32 {
        let sum = u64::from(a) + u64::from(b) + u64::from(carry);
        let value = sum as u32;
        if sets {
            let overflow = (a ^ value) & (b ^ value) & N != 0;
            self.flags(value, sum >> 32 != 0, Some(overflow));
        }
        value
    }

    fn shift(&self, value: u32, kind: u32, by: u32, is_register: bool) -> (u32, bool) {
        let carry = self.carry();
        if by == 0 {
            return match kind {
                _ if is_register => (value, carry),
                0 => (value, carry),
                1 => (0, value & N != 0),
                2 => ((value as i32 >> 31) as u32, value & N != 0),
                _ => (u32::from(carry) << 31 | value >> 1, value & 1 != 0),
            };
        }
        let wide = u64::from(value);
        match kind {
            0 if by > 32 => (0, false),
            0 => ((wide << by) as u32, wide << by >> 32 & 1 != 0),
            1 if by > 32 => (0, false),
            1 => ((wide >> by) as u32, wide >> (by - 1) & 1 != 0),
            2 => {
                let by = by.min(32);
                let wide = i64::from(value as i32);
                ((wide >> by) as u32, wide >> (by - 1) & 1 != 0)
            }
            _ => {
                let value = value.rotate_right(by & 31);
                (value, value & N != 0)
            }
        }
    }

    fn load(&mut self, at: u32, len: usize) -> Result<u32, Trap> {
        self.machine.cycles += 1;
        Ok(self.machine.read(at, len, self.is_user(), Kind::Read)?)
    }

    fn load_word(&mut self, at: u32) -> Result<u32, Trap> {
        Ok(self.load(at, 4)?.rotate_right((at & 3) * 8))
    }

    fn store(&mut self, at: u32, len: usize, value: u32) -> Done {
        self.machine.cycles += 1;
        Ok(self.machine.write(at, len, value, self.is_user())?)
    }

    fn operand(&self, op: u32) -> (u32, bool) {
        if op & 1 << 25 != 0 {
            let by = (op >> 8 & 15) * 2;
            let value = (op & 0xFF).rotate_right(by);
            return (
                value,
                if by == 0 {
                    self.carry()
                } else {
                    value & N != 0
                },
            );
        }
        let by_register = op & 1 << 4 != 0;
        let mut value = self.r[op as usize & 15];
        if by_register && op & 15 == 15 {
            value += 4;
        }
        let by = if by_register {
            self.r[op as usize >> 8 & 15] & 0xFF
        } else {
            op >> 7 & 31
        };
        self.shift(value, op >> 5 & 3, by, by_register)
    }

    fn arm(&mut self, op: u32) -> Done {
        if op >> 28 == 15 {
            if op & 0x0E00_0000 == 0x0A00_0000 {
                let to = (op << 8) as i32 >> 6;
                let to = self.r[15].wrapping_add(to as u32) | op >> 23 & 2;
                self.r[14] = self.next;
                self.jump_and_change(to | 1);
                return Ok(());
            }
            // Hints for the cache.
            return if op & 0x0D70_F000 == 0x0550_F000 {
                Ok(())
            } else {
                Err(Trap::Unknown)
            };
        }
        if !self.holds(op >> 28) {
            return Ok(());
        }
        match op >> 25 & 7 {
            0 if op & 0x90 == 0x90 => self.multiply_or_half(op),
            0 | 1 if op & 0x0190_0000 == 0x0100_0000 => self.special(op),
            0 | 1 => self.compute(op),
            3 if op & 0x10 != 0 => Err(Trap::Unknown),
            2 | 3 => self.word_or_byte(op),
            4 => self.many(op),
            5 => {
                if op & 1 << 24 != 0 {
                    self.r[14] = self.next;
                }
                let by = (op << 8) as i32 >> 6;
                self.jump(self.r[15].wrapping_add(by as u32));
                Ok(())
            }
            7 if op & 1 << 24 != 0 => Err(Trap::Call),
            7 if op & 0xF10 == 0xF10 && !self.is_user() => {
                let (register, second, number) = (op >> 16 & 15, op & 15, op >> 5 & 7);
                let which = op as usize >> 12 & 15;
                if op & 1 << 20 == 0 {
                    self.machine
                        .set_system(register, second, number, self.r[which]);
                } else {
                    assert_eq!((register, second, number), (1, 0, 0));
                    self.r[which] = self.machine.control;
                }
                Ok(())
            }
            _ => Err(Trap::Unknown),
        }
    }

    fn special(&mut self, op: u32) -> Done {
        let (low, to) = (op as usize & 15, op as usize >> 12 & 15);
        let is_saved = op & 1 << 22 != 0;
        if op & 0x0FBF_0FFF == 0x010F_0000 {
            self.r[to] = if is_saved { *self.saved() } else { self.cpsr };
        } else if op & 0x0DB0_F000 == 0x0120_F000 && (op & 1 << 25 != 0 || op & 0xF0 == 0) {
            let value = self.operand(op).0;
            let mut mask = (0..4).fold(0, |m, i| m | ((op >> (16 + i) & 1) * 0xFF) << (i * 8));
            if is_saved {
                let saved = self.saved();
                *saved = *saved & !mask | value & mask;
            } else {
                if self.is_user() {
                    mask &= 0xFF00_0000;
                }
                self.set_cpsr(self.cpsr & !mask | value & mask);
            }
        } else if op & 0x0FFF_FFD0 == 0x012F_FF10 {
            let at = self.r[low];
            if op & 0x20 != 0 {
                self.r[14] = self.next;
            }
            self.jump_and_change(at);
        } else if op & 0x0FFF_0FF0 == 0x016F_0F10 {
            self.r[to] = self.r[low].leading_zeros();
        } else if op & 0x0F90_0090 == 0x0100_0080 {
            self.multiply_halves(op);
        } else if op & 0x0F90_0FF0 == 0x0100_0050 {
            let (a, mut b) = (self.r[low] as i32, self.r[op as usize >> 16 & 15] as i32);
            if op & 1 << 22 != 0 {
                b = b.saturating_mul(2);
            }
            let is_minus = op & 1 << 21 != 0;
            let value = if is_minus {
                a.saturating_sub(b)
            } else {
                a.saturating_add(b)
            };
            self.r[to] = value as u32;
        } else {
            return Err(Trap::Unknown);
        }
        Ok(())
    }

    fn multiply_halves(&mut self, op: u32) {
        let (a, b) = (self.r[op as usize & 15], self.r[op as usize >> 8 & 15]);
        let (add, to) = (op as usize >> 12 & 15, op as usize >> 16 & 15);
        let half = |value: u32, is_high: bool| {
            i64::from(if is_high {
                (value >> 16) as i16
            } else {
                value as i16
            })
        };
        let (x, y) = (op & 1 << 5 != 0, op & 1 << 6 != 0);
        let more = i64::from(self.r[add] as i32);
        match op >> 21 & 3 {
            0 => self.r[to] = (half(a, x) * half(b, y) + more) as u32,
            1 => {
                let product = (i64::from(a as i32) * half(b, y)) >> 16;
                self.r[to] = (product + if x { 0 } else { more }) as u32;
            }
            2 => {
                let sum = (u64::from(self.r[to]) << 32 | u64::from(self.r[add])) as i64;
                let sum = sum.wrapping_add(half(a, x) * half(b, y));
                (self.r[add], self.r[to]) = (sum as u32, (sum >> 32) as u32);
            }
            _ => self.r[to] = (half(a, x) * half(b, y)) as u32,
        }
    }

    fn multiply_or_half(&mut self, op: u32) -> Done {
        let reg = |shift: u32| (op >> shift & 15) as usize;
        if op & 0x60 != 0 {
            return self.half(op);
        }
        let (a, b) = (self.r[reg(0)], self.r[reg(8)]);
        let sets = op & 1 << 20 != 0;
        if op & 0x0FC0_0000 == 0 {
            let more = if op & 1 << 21 != 0 {
                self.r[reg(12)]
            } else {
                0
            };
            let value = a.wrapping_mul(b).wrapping_add(more);
            self.r[reg(16)] = value;
            if sets {
                self.flags(value, self.carry(), None);
            }
        } else if op & 0x0F80_0000 == 0x0080_0000 {
            let mut value = if op & 1 << 22 != 0 {
                (i64::from(a as i32) * i64::from(b as i32)) as u64
            } else {
                u64::from(a) * u64::from(b)
            };
            if op & 1 << 21 != 0 {
                let more = u64::from(self.r[reg(16)]) << 32 | u64::from(self.r[reg(12)]);
                value = value.wrapping_add(more);
            }
            (self.r[reg(12)], self.r[reg(16)]) = (value as u32, (value >> 32) as u32);
            if sets {
                let shown = (value >> 32) as u32 & N | u32::from(value != 0);
                self.flags(shown, self.carry(), None);
            }
        } else if op & 0x0FB0_0F00 == 0x0100_0000 {
            let at = self.r[reg(16)];
            let len = if op & 1 << 22 != 0 { 1 } else { 4 };
            let value = if len == 1 {
                self.load(at, 1)?
            } else {
                self.load_word(at)?
            };
            self.store(at, len, a)?;
            self.r[reg(12)] = value;
        } else {
            return Err(Trap::Unknown);
        }
        Ok(())
    }

    fn half(&mut self, op: u32) -> Done {
        let (base, to) = (op as usize >> 16 & 15, op as usize >> 12 & 15);
        let by = if op & 1 << 22 != 0 {
            op >> 4 & 0xF0 | op & 15
        } else {
            self.r[op as usize & 15]
        };
        let by = if op & 1 << 23 != 0 {
            by
        } else {
            by.wrapping_neg()
        };
        let is_before = op & 1 << 24 != 0;
        let moved = self.r[base].wrapping_add(by);
        let at = if is_before { moved } else { self.r[base] };
        let value = self.r[to];
        let mut loaded = None;
        let is_load = op & 1 << 20 != 0;
        match (is_load, op >> 5 & 3) {
            (true, 1) => loaded = Some(self.load(at, 2)?),
            (true, 2) => loaded = Some(self.load(at, 1)? as i8 as u32),
            (true, _) => loaded = Some(self.load(at, 2)? as i16 as u32),
            (false, 1) => self.store(at, 2, value)?,
            (false, 2) => {
                loaded = Some(self.load(at, 4)?);
                self.r[to + 1] = self.load(at + 4, 4)?;
            }
            (false, _) => {
                self.store(at, 4, value)?;
                self.store(at + 4, 4, self.r[to + 1])?;
            }
        }
        if !is_before || op & 1 << 21 != 0 {
            self.r[base] = moved;
        }
        if let Some(value) = loaded {
            self.r[to] = value;
        }
        Ok(())
    }

    fn compute(&mut self, op: u32) -> Done {
        let (b, carry) = self.operand(op);
        let mut a = self.r[op as usize >> 16 & 15];
        if op & 1 << 25 == 0 && op & 1 << 4 != 0 && op >> 16 & 15 == 15 {
            a += 4;
        }
        let to = op as usize >> 12 & 15;
        let sets = op & 1 << 20 != 0;
        let counts = sets && to != 15;
        let before = self.carry();
        let kind = op >> 21 & 15;
        let value = match kind {
            0 | 8 => a & b,
            1 | 9 => a ^ b,
            2 => self.add(a, !b, true, counts),
            3 => self.add(b, !a, true, counts),
            4 => self.add(a, b, false, counts),
            5 => self.add(a, b, before, counts),
            6 => self.add(a, !b, before, counts),
            7 => self.add(b, !a, before, counts),
            10 => self.add(a, !b, true, true),
            11 => self.add(a, b, false, true),
            12 => a | b,
            13 => b,
            14 => a & !b,
            _ => !b,
        };
        let is_logic = matches!(kind, 0 | 1 | 8 | 9 | 12..);
        if is_logic && (counts || matches!(kind, 8 | 9)) {
            self.flags(value, carry, None);
        }
        if matches!(kind, 8..=11) {
            return Ok(());
        }
        if to == 15 {
            if sets {
                let saved = *self.saved();
                self.set_cpsr(saved);
            }
            self.jump(value);
        } else {
            self.r[to] = value;
        }
        Ok(())
    }

    fn word_or_byte(&mut self, op: u32) -> Done {
        let (base, to) = (op as usize >> 16 & 15, op as usize >> 12 & 15);
        let by = if op & 1 << 25 == 0 {
            op & 0xFFF
        } else {
            self.shift(self.r[op as usize & 15], op >> 5 & 3, op >> 7 & 31, false)
                .0
        };
        let by = if op & 1 << 23 != 0 {
            by
        } else {
            by.wrapping_neg()
        };
        let is_before = op & 1 << 24 != 0;
        let moved = self.r[base].wrapping_add(by);
        let at = if is_before { moved } else { self.r[base] };
        let is_byte = op & 1 << 22 != 0;
        let mut loaded = None;
        if op & 1 << 20 != 0 {
            loaded = Some(if is_byte {
                self.load(at, 1)?
            } else {
                self.load_word(at)?
            });
        } else {
            let value = self.r[to] + if to == 15 { 4 } else { 0 };
            self.store(at, if is_byte { 1 } else { 4 }, value)?;
        }
        if !is_before || op & 1 << 21 != 0 {
            self.r[base] = moved;
        }
        match loaded {
            Some(value) if to == 15 => self.jump_loaded(value),
            Some(value) => self.r[to] = value,
            None => {}
        }
        Ok(())
    }

    fn many(&mut self, op: u32) -> Done {
        let base = op as usize >> 16 & 15;
        let list = op & 0xFFFF;
        let len = list.count_ones() * 4;
        let (is_up, is_before) = (op & 1 << 23 != 0, op & 1 << 24 != 0);
        let is_load = op & 1 << 20 != 0;
        let is_special = op & 1 << 22 != 0;
        let first = self.r[base];
        let moved = if is_up {
            first.wrapping_add(len)
        } else {
            first.wrapping_sub(len)
        };
        let mut at = if is_up { first } else { moved };
        if is_up == is_before {
            at = at.wrapping_add(4);
        }
        // The registers of the user mode, from another one.
        let of_user = is_special && !(is_load && list & 1 << 15 != 0) && bank(self.cpsr) != 0;
        let mut values = [0; 16];
        for i in (0..16).filter(|i| list >> i & 1 != 0) {
            if is_load {
                values[i] = self.load(at & !3, 4)?;
            } else {
                let value = match i {
                    13 if of_user => self.banks[0].sp,
                    14 if of_user => self.banks[0].lr,
                    15 => self.r[15] + 4,
                    _ => self.r[i],
                };
                self.store(at & !3, 4, value)?;
            }
            at = at.wrapping_add(4);
        }
        if op & 1 << 21 != 0 {
            let is_last = is_load && list >> base == 1;
            if !is_last || list == 1 << base {
                self.r[base] = moved;
                if is_load && list >> base & 1 != 0 {
                    values[base] = moved;
                }
            }
        }
        if !is_load {
            return Ok(());
        }
        for i in (0..15).filter(|i| list >> i & 1 != 0) {
            match i {
                13 if of_user => self.banks[0].sp = values[13],
                14 if of_user => self.banks[0].lr = values[14],
                _ => self.r[i] = values[i],
            }
        }
        if list & 1 << 15 != 0 {
            if is_special {
                let saved = *self.saved();
                self.set_cpsr(saved);
                self.jump(values[15]);
            } else {
                self.jump_loaded(values[15]);
            }
        }
        Ok(())
    }

    fn thumb(&mut self, op: u32) -> Done {
        let reg = |shift: u32| (op >> shift & 7) as usize;
        let (low, mid, high) = (reg(0), reg(3), reg(6));
        let wide = reg(8);
        let byte = op & 0xFF;
        match op >> 11 {
            0..=2 => {
                let by = op >> 6 & 31;
                let (value, carry) = self.shift(self.r[mid], op >> 11, by, false);
                self.flags(value, carry, None);
                self.r[low] = value;
            }
            3 => {
                let b = if op & 1 << 10 != 0 {
                    op >> 6 & 7
                } else {
                    self.r[high]
                };
                let is_minus = op & 1 << 9 != 0;
                let b = if is_minus { !b } else { b };
                self.r[low] = self.add(self.r[mid], b, is_minus, true);
            }
            4 => {
                self.flags(byte, self.carry(), None);
                self.r[wide] = byte;
            }
            5 => {
                self.add(self.r[wide], !byte, true, true);
            }
            6 => self.r[wide] = self.add(self.r[wide], byte, false, true),
            7 => self.r[wide] = self.add(self.r[wide], !byte, true, true),
            8 if op & 1 << 10 == 0 => self.thumb_compute(op),
            8 => {
                let (from, to) = (op as usize >> 3 & 15, low | op as usize >> 4 & 8);
                let value = self.r[from];
                match op >> 8 & 3 {
                    0 if to == 15 => self.jump(self.r[15].wrapping_add(value)),
                    0 => self.r[to] = self.r[to].wrapping_add(value),
                    1 => {
                        self.add(self.r[to], !value, true, true);
                    }
                    2 if to == 15 => self.jump(value),
                    2 => self.r[to] = value,
                    _ => {
                        if op & 0x80 != 0 {
                            self.r[14] = self.next | 1;
                        }
                        self.jump_and_change(value);
                    }
                }
            }
            9 => self.r[wide] = self.load((self.r[15] & !3) + byte * 4, 4)?,
            10 | 11 => {
                let at = self.r[mid].wrapping_add(self.r[high]);
                let value = self.r[low];
                match op >> 9 & 7 {
                    0 => self.store(at, 4, value)?,
                    1 => self.store(at, 2, value)?,
                    2 => self.store(at, 1, value)?,
                    3 => self.r[low] = self.load(at, 1)? as i8 as u32,
                    4 => self.r[low] = self.load_word(at)?,
                    5 => self.r[low] = self.load(at, 2)?,
                    6 => self.r[low] = self.load(at, 1)?,
                    _ => self.r[low] = self.load(at, 2)? as i16 as u32,
                }
            }
            12..=17 => {
                let by = op >> 6 & 31;
                let (first, value) = (self.r[mid], self.r[low]);
                match op >> 11 {
                    12 => self.store(first.wrapping_add(by * 4), 4, value)?,
                    13 => self.r[low] = self.load_word(first.wrapping_add(by * 4))?,
                    14 => self.store(first.wrapping_add(by), 1, value)?,
                    15 => self.r[low] = self.load(first.wrapping_add(by), 1)?,
                    16 => self.store(first.wrapping_add(by * 2), 2, value)?,
                    _ => self.r[low] = self.load(first.wrapping_add(by * 2), 2)?,
                }
            }
            18 => self.store(self.r[13] + byte * 4, 4, self.r[wide])?,
            19 => self.r[wide] = self.load_word(self.r[13] + byte * 4)?,
            20 => self.r[wide] = (self.r[15] & !3) + byte * 4,
            21 => self.r[wide] = self.r[13] + byte * 4,
            22 | 23 => match op >> 8 & 15 {
                0 => {
                    let by = (op & 0x7F) * 4;
                    let by = if op & 0x80 != 0 {
                        by.wrapping_neg()
                    } else {
                        by
                    };
                    self.r[13] = self.r[13].wrapping_add(by);
                }
                4 | 5 => {
                    let list = byte | (op & 1 << 8) << 6;
                    return self.many(0x0920_0000 | 13 << 16 | list);
                }
                12 | 13 => {
                    let list = byte | (op & 1 << 8) << 7;
                    return self.many(0x08B0_0000 | 13 << 16 | list);
                }
                _ => return Err(Trap::Unknown),
            },
            24 => return self.many(0x08A0_0000 | (wide as u32) << 16 | byte),
            25 => return self.many(0x08B0_0000 | (wide as u32) << 16 | byte),
            26 | 27 => match op >> 8 & 15 {
                14 => return Err(Trap::Unknown),
                15 => return Err(Trap::Call),
                condition => {
                    if self.holds(condition) {
                        let by = i32::from(byte as i8) * 2;
                        self.jump(self.r[15].wrapping_add(by as u32));
                    }
                }
            },
            28 => {
                let by = (op << 21) as i32 >> 20;
                self.jump(self.r[15].wrapping_add(by as u32));
            }
            30 => {
                let by = (op << 21) as i32 >> 9;
                self.r[14] = self.r[15].wrapping_add(by as u32);
            }
            kind => {
                let to = self.r[14].wrapping_add((op & 0x7FF) * 2);
                self.r[14] = self.next | 1;
                if kind == 31 {
                    self.jump(to);
                } else {
                    self.jump_and_change(to & !3);
                }
            }
        }
        Ok(())
    }

    fn thumb_compute(&mut self, op: u32) {
        let (to, from) = (op as usize & 7, op as usize >> 3 & 7);
        let (a, b) = (self.r[to], self.r[from]);
        let before = self.carry();
        let mut shift = |kind: u32| {
            let (value, carry) = self.shift(a, kind, b & 0xFF, true);
            self.flags(value, carry, None);
            value
        };
        let value = match op >> 6 & 15 {
            2 => shift(0),
            3 => shift(1),
            4 => shift(2),
            7 => shift(3),
            5 => self.add(a, b, before, true),
            6 => self.add(a, !b, before, true),
            9 => self.add(0, !b, true, true),
            10 => {
                self.add(a, !b, true, true);
                return;
            }
            11 => {
                self.add(a, b, false, true);
                return;
            }
            kind => {
                let value = match kind {
                    0 | 8 => a & b,
                    1 => a ^ b,
                    12 => a | b,
                    13 => a.wrapping_mul(b),
                    14 => a & !b,
                    _ => !b,
                };
                self.flags(value, before, None);
                if kind == 8 {
                    return;
                }
                value
            }
        };
        self.r[to] = value;
    }
}
