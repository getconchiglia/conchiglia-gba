//! The memories in which cartridges keep the progress of a game.

use crate::ipc::SECTOR;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum Kind {
    #[default]
    Sram = 0,
    Flash = 1,
    Eeprom = 2,
}

impl Kind {
    pub fn from_number(number: u32) -> Self {
        match number {
            1 => Self::Flash,
            2 => Self::Eeprom,
            _ => Self::Sram,
        }
    }
}

/// The marks that the libraries of Nintendo leave in a game, what they stand for, and how much
/// is in that memory. The same as in the launcher, so that both agree on the length of a file.
const MARKS: [(&[u8], Kind, u32); 7] = [
    (b"EEPROM_V111", Kind::Eeprom, 512),
    (b"EEPROM_V1", Kind::Eeprom, 8 * 1024),
    (b"FLASH1M_V1", Kind::Flash, 128 * 1024),
    (b"FLASH512_V1", Kind::Flash, 64 * 1024),
    (b"FLASH_V1", Kind::Flash, 64 * 1024),
    (b"SRAM_V1", Kind::Sram, 32 * 1024),
    (b"SRAM_F_V1", Kind::Sram, 32 * 1024),
];
/// For a game without a mark.
pub const UNKNOWN: (Kind, u32) = (Kind::Sram, 64 * 1024);
/// No mark is longer.
pub const MARK_MAX: usize = 12;

/// Looks for the first mark. They begin where a number would.
pub fn detect(rom: &[u8]) -> Option<(Kind, u32)> {
    const STARTS: [u32; 3] = [
        u32::from_le_bytes(*b"EEPR"),
        u32::from_le_bytes(*b"FLAS"),
        u32::from_le_bytes(*b"SRAM"),
    ];
    let (words, _) = rom.as_chunks::<4>();
    words.iter().enumerate().find_map(|(i, word)| {
        if !STARTS.contains(&u32::from_le_bytes(*word)) {
            return None;
        }
        let text = &rom[i * 4..];
        let mark = MARKS.iter().find(|(mark, ..)| text.starts_with(mark));
        mark.map(|(_, kind, len)| (*kind, *len))
    })
}

/// The kinds as the settings name them, for games whose mark is missing or wrong.
pub fn named(name: &str) -> Option<(Kind, u32)> {
    const NAMES: [(&str, Kind, u32); 5] = [
        ("SRAM", Kind::Sram, 32 * 1024),
        ("FLASH64", Kind::Flash, 64 * 1024),
        ("FLASH128", Kind::Flash, 128 * 1024),
        ("EEPROM512", Kind::Eeprom, 512),
        ("EEPROM8K", Kind::Eeprom, 8 * 1024),
    ];
    let mut names = NAMES.iter();
    let it = names.find(|(known, ..)| known.eq_ignore_ascii_case(name))?;
    Some((it.1, it.2))
}

/// What a flash memory was asked, one step after the other.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Step {
    #[default]
    Idle,
    First,
    Second,
    /// The next byte is written as it is.
    Byte,
    /// The next one chooses a half.
    Bank,
}

/// The memory as the game sees it. The content is that of the file.
#[derive(Default)]
pub struct Chip {
    pub kind: Kind,
    pub len: u32,
    step: Step,
    is_naming: bool,
    is_erasing: bool,
    bank: u32,
    /// What is sent to an EEPROM is in bits.
    address: u32,
}

/// The bits that an EEPROM sends before the 64 of the content.
const SILENT: u32 = 4;

impl Chip {
    pub const fn new(kind: Kind, len: u32) -> Self {
        Self {
            kind,
            len,
            step: Step::Idle,
            is_naming: false,
            is_erasing: false,
            bank: 0,
            address: 0,
        }
    }

    fn place(&self, at: u32) -> usize {
        (self.bank | at & 0xFFFF) as usize & (self.len as usize - 1)
    }

    /// A byte of an SRAM or of a flash memory. `at` only counts in its last 16 bits.
    pub fn read(&self, content: &[u8], at: u32) -> u32 {
        if self.kind == Kind::Eeprom {
            return 0xFF;
        }
        if self.is_naming && at & 0xFFFE == 0 {
            // Sanyo and Panasonic, which the libraries of all games know.
            let name = if self.len > 0x1_0000 { 0x1362 } else { 0x1B32 };
            return name >> ((at & 1) * 8) & 0xFF;
        }
        content[self.place(at)].into()
    }

    pub fn write(&mut self, content: &mut [u8], changed: &mut [u8], at: u32, value: u8) {
        match self.kind {
            Kind::Eeprom => {}
            Kind::Sram => put(content, changed, self.place(at), value),
            Kind::Flash => self.command(content, changed, at & 0xFFFF, value),
        }
    }

    fn command(&mut self, content: &mut [u8], changed: &mut [u8], at: u32, value: u8) {
        let step = core::mem::take(&mut self.step);
        match (step, at, value) {
            // Writing can only clear bits, which matters to games that check.
            (Step::Byte, ..) => {
                let place = self.place(at);
                put(content, changed, place, content[place] & value);
            }
            (Step::Bank, ..) => {
                if self.len > 0x1_0000 {
                    self.bank = u32::from(value & 1) << 16;
                }
            }
            (_, _, 0xF0) => (self.is_naming, self.is_erasing) = (false, false),
            (Step::Idle, 0x5555, 0xAA) => self.step = Step::First,
            (Step::First, 0x2AAA, 0x55) => self.step = Step::Second,
            (Step::Second, 0x5555, 0x10) if self.is_erasing => {
                self.is_erasing = false;
                content[..self.len as usize].fill(0xFF);
                changed[..self.len as usize / SECTOR].fill(1);
            }
            (Step::Second, _, 0x30) if self.is_erasing => {
                self.is_erasing = false;
                let from = self.place(at & 0xF000);
                content[from..from + 0x1000].fill(0xFF);
                changed[from / SECTOR..][..0x1000 / SECTOR].fill(1);
            }
            (Step::Second, 0x5555, 0x90) => self.is_naming = true,
            (Step::Second, 0x5555, 0x80) => self.is_erasing = true,
            (Step::Second, 0x5555, 0xA0) => self.step = Step::Byte,
            (Step::Second, 0x5555, 0xB0) => self.step = Step::Bank,
            _ => {}
        }
    }

    /// `count` bits sent to an EEPROM, each the lowest of what `next` returns. The length tells
    /// how many of them are the address, so both sizes work whatever the file is.
    pub fn send(
        &mut self,
        content: &mut [u8],
        changed: &mut [u8],
        count: u32,
        mut next: impl FnMut() -> u32,
    ) {
        let mut bits = |n: u32| (0..n).fold(0_u32, |sum, _| sum << 1 | next() & 1);
        let (width, is_write) = match count {
            9 => (6, false),
            17 => (14, false),
            73 => (6, true),
            81 => (14, true),
            _ => return,
        };
        let request = bits(2);
        // Of the longer address, only ten bits count.
        self.address = (bits(width) & 0x3FF) * 8;
        if !is_write || request != 0b10 {
            return;
        }
        for i in 0..8 {
            let place = self.address as usize + i;
            let value = bits(8) as u8;
            if place < self.len as usize {
                put(content, changed, place, value);
            }
        }
    }

    /// The bit with this number of an answer.
    pub fn receive(&self, content: &[u8], number: u32) -> u32 {
        let Some(bit) = number.checked_sub(SILENT) else {
            return 0;
        };
        let place = (self.address + bit / 8) as usize;
        if bit >= 64 || place >= self.len as usize {
            return 1;
        }
        u32::from(content[place]) >> (7 - bit % 8) & 1
    }
}

fn put(content: &mut [u8], changed: &mut [u8], place: usize, value: u8) {
    // Games often write what is already there. The card lasts longer if nothing happens.
    if content[place] != value {
        content[place] = value;
        changed[place / SECTOR] = 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Cartridge {
        chip: Chip,
        content: Vec<u8>,
        changed: Vec<u8>,
    }

    impl Cartridge {
        fn new(kind: Kind, len: u32) -> Self {
            Self {
                chip: Chip::new(kind, len),
                content: vec![0xFF; len as usize],
                changed: vec![0; len as usize / SECTOR],
            }
        }
        fn write(&mut self, at: u32, value: u8) {
            self.chip
                .write(&mut self.content, &mut self.changed, at, value);
        }
        fn read(&self, at: u32) -> u32 {
            self.chip.read(&self.content, at)
        }
        fn command(&mut self, value: u8) {
            self.write(0x0E00_5555, 0xAA);
            self.write(0x0E00_2AAA, 0x55);
            self.write(0x0E00_5555, value);
        }
        fn send(&mut self, bits: &str) {
            let mut each = bits.bytes().filter(|b| *b != b' ');
            let count = each.clone().count() as u32;
            let next = || u32::from(each.next().unwrap());
            self.chip
                .send(&mut self.content, &mut self.changed, count, next);
        }
        fn receive(&self) -> u64 {
            assert!((0..4).all(|i| self.chip.receive(&self.content, i) == 0));
            let bit = |i| u64::from(self.chip.receive(&self.content, i));
            (4..68).fold(0, |sum, i| sum << 1 | bit(i))
        }
        fn changes(&self) -> usize {
            self.changed.iter().filter(|c| **c != 0).count()
        }
    }

    #[test]
    fn knows_the_marks() {
        let found = |mark: &str| {
            let mut rom = vec![0; 0x100];
            rom.extend(mark.as_bytes());
            rom.extend([0; 7]);
            detect(&rom)
        };
        for (mark, kind, len) in [
            ("EEPROM_V111", Kind::Eeprom, 512),
            ("EEPROM_V124", Kind::Eeprom, 8192),
            ("SRAM_V113", Kind::Sram, 32768),
            ("SRAM_F_V103", Kind::Sram, 32768),
            ("FLASH_V126", Kind::Flash, 65536),
            ("FLASH512_V131", Kind::Flash, 65536),
            ("FLASH1M_V103", Kind::Flash, 131_072),
        ] {
            assert_eq!(found(mark), Some((kind, len)), "{mark}");
        }
        assert_eq!(found("SRAM"), None);
        assert_eq!(found(" SRAM_V113"), None);
        assert_eq!(detect(b"EEPR"), None);
        assert_eq!(named("flash128"), Some((Kind::Flash, 0x2_0000)));
        assert_eq!(named("auto"), None);
    }

    #[test]
    fn sram() {
        let mut it = Cartridge::new(Kind::Sram, 0x8000);
        it.write(0x0E00_0005, 7);
        assert_eq!((it.read(0x0E00_0005), it.read(0x0F00_8005)), (7, 7));
        it.write(0x0E00_0005, 7);
        assert_eq!((it.changed[0], it.changes()), (1, 1));
        // What is already there does not reach the card.
        it.changed.fill(0);
        it.write(0x0E00_0005, 7);
        assert_eq!(it.changes(), 0);
    }

    #[test]
    fn flash() {
        let mut it = Cartridge::new(Kind::Flash, 0x2_0000);
        it.command(0x90);
        assert_eq!((it.read(0), it.read(1)), (0x62, 0x13));
        it.write(0, 0xF0);
        assert_eq!(it.read(0), 0xFF);
        // Without the command, nothing is written.
        it.write(0x10, 1);
        assert_eq!(it.read(0x10), 0xFF);
        it.command(0xA0);
        it.write(0x5555, 0xF0);
        assert_eq!(it.read(0x5555), 0xF0);
        // The other half.
        it.command(0xB0);
        it.write(0, 1);
        assert_eq!(it.read(0x5555), 0xFF);
        it.command(0xA0);
        it.write(0x5555, 0x0F);
        assert_eq!((it.content[0x5555], it.content[0x1_5555]), (0xF0, 0x0F));
        // One part, then everything.
        it.command(0x80);
        it.write(0x5555, 0xAA);
        it.write(0x2AAA, 0x55);
        it.write(0x5000, 0x30);
        assert_eq!((it.content[0x5555], it.content[0x1_5555]), (0xF0, 0xFF));
        it.command(0x80);
        it.command(0x10);
        assert!(it.content.iter().all(|b| *b == 0xFF));
        assert_eq!(it.changes(), 256);
        assert_eq!(Cartridge::new(Kind::Flash, 0x1_0000).read(0), 0xFF);
    }

    #[test]
    fn eeprom() {
        let data = format!("{:064b}", 0x0123_4567_89AB_CDEF_u64);
        for (len, address, width) in [(512, 3, 6), (8192, 1000, 14)] {
            let mut it = Cartridge::new(Kind::Eeprom, len);
            it.send(&format!("10 {address:0width$b} {data} 0"));
            // In the file, the bytes are in the order in which they come.
            let place = address as usize * 8;
            assert_eq!(it.content[place..place + 2], [0x01, 0x23]);
            assert_eq!(it.changes(), 1);
            it.send(&format!("11 {address:0width$b} 0"));
            assert_eq!(it.receive(), 0x0123_4567_89AB_CDEF);
            it.send(&format!("11 {:0width$b} 0", address + 1));
            assert_eq!(it.receive(), u64::MAX);
            // It is always ready.
            assert_eq!(it.chip.receive(&it.content, 70), 1);
        }
    }
}
