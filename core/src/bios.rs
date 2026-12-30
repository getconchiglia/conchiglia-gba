//! The functions of the system that games call.
//!
//! They are written from the description in [GBATEK](https://problemkaputt.de/gbatek.htm), so no
//! file from a console is needed. Those that wait or touch the hardware are in the hypervisor.

use crate::cpu::Bus;

/// The quotient, the remainder, and the quotient without its sign.
pub fn div(number: i32, by: i32) -> (i32, i32, u32) {
    if by == 0 {
        // A console does not come back. Something harmless is better.
        return (if number < 0 { -1 } else { 1 }, number, 1);
    }
    let quotient = number.wrapping_div(by);
    (quotient, number.wrapping_rem(by), quotient.unsigned_abs())
}

pub fn sqrt(number: u32) -> u32 {
    let (mut left, mut root) = (number, 0);
    let mut bit = 1 << 30;
    while bit > left {
        bit >>= 2;
    }
    while bit != 0 {
        if left >= root + bit {
            left -= root + bit;
            root = (root >> 1) + bit;
        } else {
            root >>= 1;
        }
        bit >>= 2;
    }
    root
}

/// Of a number with 14 bits after the point. A right angle is 0x4000.
pub fn arctan(tan: i32) -> i32 {
    const STEPS: [i32; 7] = [0x390, 0x91C, 0xFB6, 0x16AA, 0x2081, 0x3651, 0xA2F9];
    let square = -(tan.wrapping_mul(tan) >> 14);
    let sum = STEPS.iter().fold(0xA9, |sum: i32, step| {
        (sum.wrapping_mul(square) >> 14).wrapping_add(*step)
    });
    tan.wrapping_mul(sum) >> 16
}

/// The angle of a point, from 0 to 0xFFFF.
pub fn arctan2(x: i32, y: i32) -> u32 {
    let ratio = |a: i32, b: i32| arctan((a << 14).wrapping_div(b));
    let angle = match (x, y) {
        (0.., 0) => 0,
        (_, 0) => 0x8000,
        (0, 1..) => 0x4000,
        (0, _) => 0xC000,
        _ if x.wrapping_abs() >= y.wrapping_abs() => ratio(y, x) + if x < 0 { 0x8000 } else { 0 },
        _ => (if y > 0 { 0x4000 } else { 0xC000 }) - ratio(x, y),
    };
    angle as u32 & 0xFFFF
}

/// A quarter of a turn, with 14 bits after the point.
const SINE: [i16; 65] = [
    0, 402, 804, 1205, 1606, 2006, 2404, 2801, 3196, 3590, 3981, 4370, 4756, 5139, 5520, 5897,
    6270, 6639, 7005, 7366, 7723, 8076, 8423, 8765, 9102, 9434, 9760, 10080, 10394, 10702, 11003,
    11297, 11585, 11866, 12140, 12406, 12665, 12916, 13160, 13395, 13623, 13842, 14053, 14256,
    14449, 14635, 14811, 14978, 15137, 15286, 15426, 15557, 15679, 15791, 15893, 15986, 16069,
    16143, 16207, 16261, 16305, 16340, 16364, 16379, 16384,
];

/// `turn` is a part of 256.
fn sine(turn: u32) -> i32 {
    let at = turn as usize & 0x7F;
    let value = i32::from(SINE[if at > 64 { 128 - at } else { at }]);
    if turn & 0x80 != 0 { -value } else { value }
}

fn cosine(turn: u32) -> i32 {
    sine(turn.wrapping_add(64))
}

/// How a picture is turned and stretched.
fn affine(scale_x: i32, scale_y: i32, turn: u32) -> [i32; 4] {
    let (sin, cos) = (sine(turn), cosine(turn));
    [
        (scale_x * cos) >> 14,
        -((scale_x * sin) >> 14),
        (scale_y * sin) >> 14,
        (scale_y * cos) >> 14,
    ]
}

fn signed16(bus: &mut impl Bus, at: u32) -> i32 {
    bus.read16(at) as i16 as i32
}

pub fn bg_affine_set(bus: &mut impl Bus, mut from: u32, mut to: u32, count: u32) {
    for _ in 0..count {
        let center = [0, 4].map(|at| bus.read32(from + at) as i32);
        let [x, y, scale_x, scale_y] = [8, 10, 12, 14].map(|at| signed16(bus, from + at));
        let turn = bus.read16(from + 16) >> 8;
        let matrix = affine(scale_x, scale_y, turn);
        for (value, at) in matrix.into_iter().zip([0, 2, 4, 6]) {
            bus.write16(to + at, value as u32 & 0xFFFF);
        }
        let [a, b, c, d] = matrix;
        bus.write32(to + 8, (center[0] - (a * x + b * y)) as u32);
        bus.write32(to + 12, (center[1] - (c * x + d * y)) as u32);
        from += 20;
        to += 16;
    }
}

/// `step` is the distance between two values.
pub fn obj_affine_set(bus: &mut impl Bus, mut from: u32, mut to: u32, count: u32, step: u32) {
    for _ in 0..count {
        let (scale_x, scale_y) = (signed16(bus, from), signed16(bus, from + 2));
        let turn = bus.read16(from + 4) >> 8;
        for value in affine(scale_x, scale_y, turn) {
            bus.write16(to, value as u32 & 0xFFFF);
            to = to.wrapping_add(step);
        }
        from += 8;
    }
}

/// Reads bytes one after the other, but asks the memory for words.
struct Reader {
    at: u32,
    word: u32,
}

impl Reader {
    fn new(bus: &mut impl Bus, at: u32) -> Self {
        let word = bus.read32(at & !3) >> ((at & 3) * 8);
        Self { at, word }
    }

    #[inline(always)]
    fn next(&mut self, bus: &mut impl Bus) -> u32 {
        let byte = self.word & 0xFF;
        self.at = self.at.wrapping_add(1);
        self.word = if self.at & 3 == 0 {
            bus.read32(self.at)
        } else {
            self.word >> 8
        };
        byte
    }

    fn word(&mut self, bus: &mut impl Bus) -> u32 {
        (0..4).fold(0, |word, i| word | self.next(bus) << (i * 8))
    }
}

/// Where the unpacked bytes go. They are written four at a time: the video memory does not take
/// single ones, and the others take as long for each as for four.
struct Writer {
    at: u32,
    end: u32,
    is_video: bool,
    /// The word at `at`, as far as it is known.
    word: u32,
}

impl Writer {
    fn new(bus: &mut impl Bus, at: u32, len: u32, is_video: bool) -> Self {
        let before = (at & 3) * 8;
        let word = match before {
            0 => 0,
            _ => bus.read32(at & !3) & ((1 << before) - 1),
        };
        Self {
            at,
            end: at.wrapping_add(len),
            is_video,
            word,
        }
    }

    fn is_full(&self) -> bool {
        self.at == self.end
    }

    #[inline(always)]
    fn put(&mut self, bus: &mut impl Bus, byte: u32) {
        self.word |= byte << ((self.at & 3) * 8);
        self.at = self.at.wrapping_add(1);
        if self.at & 3 == 0 {
            bus.write32(self.at.wrapping_sub(4), self.word);
            self.word = 0;
        }
    }

    /// A byte that was written before.
    #[inline(always)]
    fn back(&self, bus: &mut impl Bus, distance: u32) -> u32 {
        let at = self.at.wrapping_sub(distance);
        if at & !3 == self.at & !3 {
            self.word >> ((at & 3) * 8) & 0xFF
        } else {
            bus.read8(at)
        }
    }

    /// Writes what is left. A single byte does not reach the video memory.
    fn finish(self, bus: &mut impl Bus) {
        let (first, left) = (self.at & !3, self.at & 3);
        if left & 2 != 0 {
            bus.write16(first, self.word & 0xFFFF);
        }
        if left & 1 != 0 && !self.is_video {
            let last = left & 2;
            bus.write8(first + last, self.word >> (last * 8) & 0xFF);
        }
    }
}

/// The compressed data and the room for it. The length is in the first word.
fn open(bus: &mut impl Bus, from: u32, to: u32, is_video: bool) -> (Reader, Writer, u32) {
    let mut reader = Reader::new(bus, from);
    let header = reader.word(bus);
    let writer = Writer::new(bus, to, header >> 8, is_video);
    (reader, writer, header)
}

pub fn lz77(bus: &mut impl Bus, from: u32, to: u32, is_video: bool) {
    let (mut reader, mut writer, _) = open(bus, from, to, is_video);
    while !writer.is_full() {
        let mut kinds = reader.next(bus) << 24;
        for _ in 0..8 {
            if writer.is_full() {
                break;
            }
            if kinds & 1 << 31 == 0 {
                let byte = reader.next(bus);
                writer.put(bus, byte);
            } else {
                let first = reader.next(bus);
                let distance = ((first & 15) << 8 | reader.next(bus)) + 1;
                for _ in 0..(first >> 4) + 3 {
                    if writer.is_full() {
                        break;
                    }
                    let byte = writer.back(bus, distance);
                    writer.put(bus, byte);
                }
            }
            kinds <<= 1;
        }
    }
    writer.finish(bus);
}

pub fn run_length(bus: &mut impl Bus, from: u32, to: u32, is_video: bool) {
    let (mut reader, mut writer, _) = open(bus, from, to, is_video);
    while !writer.is_full() {
        let kind = reader.next(bus);
        let is_same = kind & 0x80 != 0;
        let len = (kind & 0x7F) + if is_same { 3 } else { 1 };
        let mut byte = 0;
        for i in 0..len {
            if i == 0 || !is_same {
                byte = reader.next(bus);
            }
            if !writer.is_full() {
                writer.put(bus, byte);
            }
        }
    }
    writer.finish(bus);
}

pub fn huffman(bus: &mut impl Bus, from: u32, to: u32) {
    let header = bus.read32(from & !3);
    let (width, mut left) = (header & 15, header >> 8);
    if !matches!(width, 4 | 8) {
        return;
    }
    let tree = from + 5;
    let mut data = from + 4 + (bus.read8(from + 4) + 1) * 2;
    let mut to = to;
    let (mut out, mut filled) = (0, 0);
    let mut node_at = tree;
    let mut node = bus.read8(node_at);
    while left > 0 {
        let mut bits = bus.read32(data & !3);
        data += 4;
        for _ in 0..32 {
            let side = bits >> 31;
            bits <<= 1;
            let child = (node_at & !1) + (node & 0x3F) * 2 + 2 + side;
            let value = bus.read8(child);
            if node & (0x80 >> side) == 0 {
                (node_at, node) = (child, value);
                continue;
            }
            out |= (value & ((1 << width) - 1)) << filled;
            filled += width;
            (node_at, node) = (tree, bus.read8(tree));
            if filled == 32 {
                bus.write32(to & !3, out);
                to += 4;
                (out, filled) = (0, 0);
                left = left.saturating_sub(4);
                if left == 0 {
                    return;
                }
            }
        }
    }
}

/// Each value is the difference from the one before.
pub fn difference8(bus: &mut impl Bus, from: u32, to: u32, is_video: bool) {
    let (mut reader, mut writer, _) = open(bus, from, to, is_video);
    let mut value = 0;
    while !writer.is_full() {
        value = (value + reader.next(bus)) & 0xFF;
        writer.put(bus, value);
    }
    writer.finish(bus);
}

pub fn difference16(bus: &mut impl Bus, from: u32, to: u32) {
    let (mut reader, writer, _) = open(bus, from, to, true);
    let (mut value, mut at) = (0, writer.at & !1);
    for _ in 0..(writer.end.wrapping_sub(writer.at)).div_ceil(2) {
        let low = reader.next(bus);
        value = (value + (low | reader.next(bus) << 8)) & 0xFFFF;
        bus.write16(at, value);
        at = at.wrapping_add(2);
    }
}

/// Gives more bits to each value. `how` is the address of the description.
pub fn bit_unpack(bus: &mut impl Bus, from: u32, to: u32, how: u32) {
    let len = bus.read16(how & !1);
    let (narrow, wide) = (bus.read8(how + 2), bus.read8(how + 3));
    let last = bus.read32((how + 4) & !3);
    let (offset, with_zeros) = (last & !(1 << 31), last >> 31 != 0);
    if !matches!(narrow, 1 | 2 | 4 | 8) || !matches!(wide, 1 | 2 | 4 | 8 | 16 | 32) {
        return;
    }
    let mut reader = Reader::new(bus, from);
    let (mut to, mut out, mut filled) = (to & !3, 0, 0);
    for _ in 0..len {
        let byte = reader.next(bus);
        for part in 0..8 / narrow {
            let mut value = byte >> (part * narrow) & ((1 << narrow) - 1);
            if value != 0 || with_zeros {
                value = value.wrapping_add(offset);
            }
            out |= value << filled;
            filled += wide;
            if filled == 32 {
                bus.write32(to, out);
                to = to.wrapping_add(4);
                (out, filled) = (0, 0);
            }
        }
    }
}

/// How fast to play a sound recorded at the speed `base` for the key 180, to hear `key` and
/// `fine` parts of 256 more.
pub fn key_to_speed(base: u32, key: u32, fine: u32) -> u32 {
    /// An octave, the last one that fits.
    const KEYS: [u32; 12] = [
        2147483648, 2275179671, 2410468894, 2553802834, 2705659852, 2866546760, 3037000500,
        3217589947, 3408917802, 3611622603, 3826380858, 4053909305,
    ];
    let high = |a: u32, b: u32| ((u64::from(a) * u64::from(b)) >> 32) as u32;
    let (key, fine) = if key > 178 {
        (178, 255)
    } else {
        (key, fine & 0xFF)
    };
    let speed = |key: u32| KEYS[(key % 12) as usize] >> (14 - key / 12);
    let (this, next) = (speed(key), speed(key + 1));
    high(base, this + high(next - this, fine << 24))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Memory(Vec<u8>);

    impl Memory {
        const LEN: usize = 0x4000;
        const TO: u32 = 0x2000;

        fn new(data: &[u8]) -> Self {
            let mut memory = data.to_vec();
            memory.resize(Self::LEN, 0xEE);
            Self(memory)
        }

        fn to(&self, len: usize) -> &[u8] {
            // Nothing is written after the end.
            let to = Self::TO as usize;
            assert!(
                self.0[to + len.next_multiple_of(4)..]
                    .iter()
                    .all(|b| *b == 0xEE)
            );
            &self.0[to..to + len]
        }
    }

    impl Bus for Memory {
        fn read8(&mut self, at: u32) -> u32 {
            self.0[at as usize].into()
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
            self.0[at as usize] = value.try_into().unwrap();
        }
        fn write16(&mut self, at: u32, value: u32) {
            assert_eq!(at & 1, 0);
            self.write8(at, value & 0xFF);
            self.write8(at + 1, value >> 8);
        }
        fn write32(&mut self, at: u32, value: u32) {
            assert_eq!(at & 3, 0);
            self.write16(at, value & 0xFFFF);
            self.write16(at + 2, value >> 16);
        }
    }

    fn header(kind: u32, len: usize) -> Vec<u8> {
        ((len as u32) << 8 | kind).to_le_bytes().to_vec()
    }

    /// Something with repetitions.
    fn sample(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i % 23 * (i / 200)) as u8).collect()
    }

    #[test]
    fn arithmetic() {
        assert_eq!(div(7, 2), (3, 1, 3));
        assert_eq!(div(-7, 2), (-3, -1, 3));
        assert_eq!(div(i32::MIN, -1), (i32::MIN, 0, 1 << 31));
        assert_eq!(div(-5, 0), (-1, -5, 1));
        for number in [0, 1, 3, 4, 24, 25, 65535, 65536, 1 << 30, u32::MAX] {
            assert_eq!(sqrt(number), f64::from(number).sqrt() as u32, "{number}");
        }
    }

    #[test]
    fn angles() {
        for (x, y) in [(1, 0), (5, 2), (3, 3), (2, 5), (0, 1), (-2, 5), (-5, 2)] {
            for (x, y) in [(x, y), (-x, -y)] {
                let (x, y) = (x * 100, y * 100);
                let turn = f64::from(y).atan2(f64::from(x)) / std::f64::consts::TAU;
                let wanted = (turn.rem_euclid(1.0) * 65536.0) as i32;
                let off = (arctan2(x, y) as i32 - wanted).rem_euclid(65536);
                assert!(off.min(65536 - off) < 16, "{x} {y}");
            }
        }
        for turn in 0..256 {
            let wanted = (f64::from(turn) / 256.0 * std::f64::consts::TAU).sin() * 16384.0;
            assert!((f64::from(sine(turn)) - wanted).abs() <= 0.51, "{turn}");
        }
    }

    #[test]
    fn turned_pictures() {
        let mut data = Vec::new();
        data.extend(0x1000_i32.to_le_bytes());
        data.extend(0x2000_i32.to_le_bytes());
        // At 120, 80, twice as small, a quarter of a turn.
        for value in [120_i16, 80, 0x200, 0x200, 0x4000] {
            data.extend(value.to_le_bytes());
        }
        let mut memory = Memory::new(&data);
        bg_affine_set(&mut memory, 0, Memory::TO, 1);
        let half = |at: usize| i16::from_le_bytes([memory.0[at], memory.0[at + 1]]);
        let to = Memory::TO as usize;
        assert_eq!([0, 2, 4, 6].map(|i| half(to + i)), [0, -0x200, 0x200, 0]);
        let at = |at: u32| {
            memory.0[(Memory::TO + at) as usize..][..4]
                .try_into()
                .unwrap()
        };
        assert_eq!(i32::from_le_bytes(at(8)), 0x1000 + 0x200 * 80);
        assert_eq!(i32::from_le_bytes(at(12)), 0x2000 - 0x200 * 120);

        let mut memory = Memory::new(&[0, 1, 0x80, 0, 0, 0, 0, 0]);
        obj_affine_set(&mut memory, 0, Memory::TO, 1, 8);
        for (i, value) in [0x100, 0, 0, 0x80].into_iter().enumerate() {
            assert_eq!(memory.read16(Memory::TO + i as u32 * 8), value);
        }
    }

    /// Finds repetitions in the simplest way.
    fn pack_lz77(data: &[u8], nearest: usize) -> Vec<u8> {
        let mut out = header(0x10, data.len());
        let mut at = 0;
        while at < data.len() {
            let kinds = out.len();
            out.push(0);
            for bit in 0..8 {
                if at == data.len() {
                    break;
                }
                let same = |back: &usize| {
                    let len = (0..18).take_while(|i| data.get(at + i) == data.get(at + i - back));
                    len.count().min(data.len() - at)
                };
                let best = (nearest..=at.min(4096)).max_by_key(same);
                match best.map(|back| (back, same(&back))) {
                    Some((back, len @ 3..)) => {
                        out[kinds] |= 0x80 >> bit;
                        out.push(((len - 3) << 4 | (back - 1) >> 8) as u8);
                        out.push((back - 1) as u8);
                        at += len;
                    }
                    _ => {
                        out.push(data[at]);
                        at += 1;
                    }
                }
            }
        }
        out
    }

    #[test]
    fn unpacks_lz77() {
        for len in [1, 2, 9, 1000, 4097] {
            let data = sample(len);
            // For the video memory, the nearest byte cannot be used.
            for (is_video, nearest) in [(false, 1), (true, 2)] {
                let mut memory = Memory::new(&pack_lz77(&data, nearest));
                lz77(&mut memory, 0, Memory::TO, is_video);
                let whole = if is_video { len & !1 } else { len };
                assert_eq!(memory.to(len)[..whole], data[..whole], "{len}");
            }
        }
    }

    /// What is next to the unpacked bytes stays as it is.
    #[test]
    fn unpacks_anywhere() {
        for len in [1, 2, 3, 5, 100] {
            let data = sample(300)[200..200 + len].to_vec();
            for shift in 0..4 {
                let mut memory = Memory::new(&pack_lz77(&data, 1));
                lz77(&mut memory, 0, Memory::TO + shift, false);
                let first = (Memory::TO + shift) as usize;
                assert_eq!(memory.0[first..first + len], data, "{len} {shift}");
                assert_eq!([memory.0[first - 1], memory.0[first + len]], [0xEE; 2]);
            }
        }
    }

    #[test]
    fn unpacks_runs() {
        let mut data = header(0x30, 12);
        data.extend([0x84, 7, 0x02, 1, 2, 3, 0xFF, 9]);
        for is_video in [false, true] {
            let mut memory = Memory::new(&data);
            run_length(&mut memory, 0, Memory::TO, is_video);
            assert_eq!(memory.to(12), [7, 7, 7, 7, 7, 7, 7, 1, 2, 3, 9, 9]);
        }
    }

    #[test]
    fn unpacks_huffman() {
        // A is 0, B is 10, C is 11.
        let mut data = header(0x28, 8);
        data.extend([3, 0x80, b'A', 0xC0, b'B', b'C', 0, 0]);
        // A B C A A C B A
        let bits: u32 = 0b0_10_11_0_0_11_10_0 << 20;
        data.extend(bits.to_le_bytes());
        let mut memory = Memory::new(&data);
        huffman(&mut memory, 0, Memory::TO);
        assert_eq!(memory.to(8), *b"ABCAACBA");
    }

    #[test]
    fn unpacks_differences() {
        let mut data = header(0x81, 6);
        data.extend([5, 1, 1, 0xFF, 0, 0xFB]);
        for is_video in [false, true] {
            let mut memory = Memory::new(&data);
            difference8(&mut memory, 0, Memory::TO, is_video);
            assert_eq!(memory.to(6), [5, 6, 7, 6, 6, 1]);
        }
        let mut data = header(0x82, 6);
        data.extend([0xFF, 0x00, 0x01, 0x00, 0x00, 0xFF]);
        let mut memory = Memory::new(&data);
        difference16(&mut memory, 0, Memory::TO);
        assert_eq!(memory.to(6), [0xFF, 0, 0, 1, 0, 0]);
    }

    #[test]
    fn widens_bits() {
        let how = 0x100;
        for with_zeros in [false, true] {
            let mut memory = Memory::new(&[0b11_00_00_01, 0b00_00_10_01]);
            memory.write16(how, 2);
            memory.write8(how + 2, 2);
            memory.write8(how + 3, 8);
            memory.write32(how + 4, 2 | u32::from(with_zeros) << 31);
            bit_unpack(&mut memory, 0, Memory::TO, how);
            let bytes = memory.to(8);
            let zero = if with_zeros { 2 } else { 0 };
            assert_eq!(bytes, [3, zero, zero, 5, 3, 4, zero, zero]);
        }
    }

    #[test]
    fn keys_are_an_octave_apart() {
        // At the key 60, a sound has the speed at which it was recorded, with ten bits more.
        assert_eq!(key_to_speed(8000 << 10, 60, 0), 8000 << 10 >> 10);
        assert_eq!(key_to_speed(8000 << 10, 72, 0), 16000);
        let half = key_to_speed(8000 << 10, 60, 128);
        assert!((8230..8240).contains(&half), "{half}");
        key_to_speed(u32::MAX, u32::MAX, 255);
    }
}
