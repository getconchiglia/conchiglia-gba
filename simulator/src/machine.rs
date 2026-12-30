//! The memory of the console as the ARM9 sees it: protection, caches, fast memories, and the
//! registers that the hypervisor uses.
//!
//! The caches are real ones, with content of their own. When a program reads something from
//! them that has changed in memory meanwhile, this is counted, since on a console it would be a
//! mistake that comes and goes.

use gba_core::ipc::{From7, From9, SECTOR, SHARED, Shared};
use std::mem::offset_of;

/// In cycles of the ARM9, twice as many as those of everything else.
const LINE: u64 = 355 * 6 * 2;
const LINE_END: u64 = 1606 * 2;
const LINES: u32 = 263;
/// How long the card takes.
const CARD: u64 = 200_000;

const IRQ_VBLANK: u32 = 1;
const IRQ_HBLANK: u32 = 2;
const IRQ_VCOUNT: u32 = 4;

/// The processor may not do this.
#[derive(Debug)]
pub struct Refused;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Read,
    Write,
    Code,
}

#[derive(Clone)]
struct Way {
    tag: u32,
    is_full: bool,
    bytes: [u8; 32],
}

/// Four places for each line of 32 bytes.
struct Cache {
    ways: Vec<Way>,
    sets: u32,
    next: usize,
}

impl Cache {
    fn new(len: u32) -> Self {
        let empty = Way {
            tag: 0,
            is_full: false,
            bytes: [0; 32],
        };
        Self {
            ways: vec![empty; len as usize / 32],
            sets: len / 32 / 4,
            next: 0,
        }
    }

    fn find(&mut self, at: u32) -> Option<&mut Way> {
        let set = (at / 32 % self.sets) as usize * 4;
        let ways = &mut self.ways[set..set + 4];
        ways.iter_mut()
            .find(|way| way.is_full && way.tag == at / 32)
    }

    fn fill(&mut self, at: u32, bytes: [u8; 32]) {
        self.next = (self.next + 1) % 4;
        let place = (at / 32 % self.sets) as usize * 4 + self.next;
        self.ways[place] = Way {
            tag: at / 32,
            is_full: true,
            bytes,
        };
    }

    fn forget_all(&mut self) {
        self.ways.iter_mut().for_each(|way| way.is_full = false);
    }
}

#[derive(Clone, Copy, Default)]
struct Timer {
    reload: u16,
    control: u16,
    count: u32,
    /// Cycles that are not yet a whole step.
    rest: u64,
}

/// What a page of 4 KB allows, as worked out from the regions.
#[derive(Clone, Copy, Default)]
struct Page {
    tag: u32,
    is_known: bool,
    rights: [u8; 2],
    is_cached: [bool; 2],
}

pub struct Machine {
    pub main: Vec<u8>,
    shared: Vec<u8>,
    itcm: Vec<u8>,
    dtcm: Vec<u8>,
    palette: Vec<u8>,
    sprites: Vec<u8>,
    vram: Vec<u8>,
    /// For each 16 KB from 0x06000000 on, where it is in `vram`.
    vram_map: Vec<Option<u32>>,
    io: Vec<u8>,
    timers: [Timer; 4],
    timers_at: u64,
    pub control: u32,
    regions: [u32; 8],
    rights: [u32; 2],
    cached: [u32; 2],
    tcm: [u32; 2],
    pages: Vec<Page>,
    data_cache: Cache,
    code_cache: Cache,
    pub cycles: u64,
    next_event: u64,
    line: u32,
    is_line_end: bool,
    pub is_waiting: bool,
    pub keys: u16,
    rom: Vec<u8>,
    disk_at: Option<u64>,
    pub orders: Vec<u32>,
    orders_done: u32,
    pub stale: Vec<String>,
    pub nowhere: u32,
    pub log: Vec<String>,
    pub frames: u32,
    pub has_left: bool,
    pub pc: u32,
}

fn get(bytes: &[u8], at: usize, len: usize) -> u32 {
    (0..len).fold(0, |sum, i| sum | u32::from(bytes[at + i]) << (i * 8))
}

fn put(bytes: &mut [u8], at: usize, len: usize, value: u32) {
    bytes[at..at + len].copy_from_slice(&value.to_le_bytes()[..len]);
}

impl Machine {
    pub fn new(is_dsi: bool, rom: Vec<u8>) -> Self {
        let mut machine = Self {
            main: vec![0; if is_dsi { 16 << 20 } else { 4 << 20 }],
            shared: vec![0; 0x8000],
            itcm: vec![0; 0x8000],
            dtcm: vec![0; 0x4000],
            palette: vec![0; 0x800],
            sprites: vec![0; 0x800],
            vram: vec![0; 0xA_4000],
            vram_map: Vec::new(),
            io: vec![0; 0x1_0000],
            timers: Default::default(),
            timers_at: 0,
            control: 0x2078,
            regions: [0; 8],
            rights: [0; 2],
            cached: [0; 2],
            tcm: [0; 2],
            pages: vec![Page::default(); 1024],
            data_cache: Cache::new(4 * 1024),
            code_cache: Cache::new(8 * 1024),
            cycles: 0,
            next_event: LINE_END,
            line: 0,
            is_line_end: false,
            is_waiting: false,
            keys: 0x3FF,
            rom,
            disk_at: None,
            orders: Vec::new(),
            orders_done: 0,
            stale: Vec::new(),
            nowhere: 0,
            log: Vec::new(),
            frames: 0,
            has_left: false,
            pc: 0,
        };
        // Whatever was there before.
        for (i, byte) in machine.shared.iter_mut().enumerate() {
            *byte = i as u8 ^ 0x5A;
        }
        machine.map_vram();
        machine
    }

    // ---- What the other processor sees: the memory itself. ----

    pub fn at(&self, at: usize) -> usize {
        at & (self.main.len() - 1)
    }

    pub fn peek(&self, at: usize) -> u32 {
        get(&self.main, self.at(at), 4)
    }

    pub fn poke(&mut self, at: usize, value: u32) {
        let at = self.at(at);
        put(&mut self.main, at, 4, value);
    }

    /// What the ARM7 says about the keys that a GBA does not have.
    pub fn set_other_keys(&mut self, keys: u32) {
        self.poke(Self::from7(offset_of!(From7, keys)), keys);
    }

    /// Whether the second unit, which shows the picture, has the lower screen.
    pub fn is_below(&self) -> bool {
        get(&self.io, 0x304, 4) & 1 << 15 != 0
    }

    /// The enlargement of the layer that shows the picture.
    pub fn screen(&self) -> u32 {
        get(&self.io, 0x1030, 2)
    }

    fn from9(field: usize) -> usize {
        SHARED + offset_of!(Shared, from9) + field
    }

    fn from7(field: usize) -> usize {
        SHARED + offset_of!(Shared, from7) + field
    }

    fn call(&mut self) {
        let asked = self.peek(Self::from9(offset_of!(From9, disk_asked)));
        if asked != self.peek(Self::from7(offset_of!(From7, disk_served))) {
            self.disk_at.get_or_insert(self.cycles + CARD);
            self.next_event = self.next_event.min(self.cycles + CARD);
        }
        let ordered = self.peek(Self::from9(offset_of!(From9, ordered)));
        while self.orders_done != ordered {
            let place = self.orders_done as usize % gba_core::ipc::ORDERS * 4;
            self.orders
                .push(self.peek(Self::from9(offset_of!(From9, orders) + place)));
            self.orders_done = self.orders_done.wrapping_add(1);
        }
        self.has_left |= self.peek(Self::from9(offset_of!(From9, leave))) != 0;
    }

    fn serve_disk(&mut self) {
        let field = |field| self.peek(Self::from9(field)) as usize;
        let from = field(offset_of!(From9, disk_sector)) * SECTOR;
        let len = field(offset_of!(From9, disk_count)) * SECTOR;
        let to = self.at(field(offset_of!(From9, disk_into)));
        let asked = field(offset_of!(From9, disk_asked)) as u32;
        for i in 0..len {
            self.main[to + i] = self.rom.get(from + i).copied().unwrap_or(0);
        }
        self.poke(Self::from7(offset_of!(From7, disk_served)), asked);
    }

    /// The third bank of the memory for pictures, where the hypervisor writes when it stops.
    pub fn still_picture(&self) -> Vec<u8> {
        let mut file = b"P6 256 192 255\n".to_vec();
        for i in 0..256 * 192 {
            let color = get(&self.vram, 0x4_0000 + i * 2, 2);
            file.extend([0, 5, 10].map(|shift| ((color >> shift & 31) * 255 / 31) as u8));
        }
        file
    }

    // ---- Time ----

    fn flag(&mut self, line: u32) {
        let flags = get(&self.io, 0x214, 4) | line;
        put(&mut self.io, 0x214, 4, flags);
    }

    pub fn is_interrupted(&self) -> bool {
        self.io[0x208] & 1 != 0 && get(&self.io, 0x210, 4) & get(&self.io, 0x214, 4) != 0
    }

    fn run_timers(&mut self) {
        let mut passed = (self.cycles - self.timers_at) / 2;
        self.timers_at += passed * 2;
        while passed > 0 {
            // In steps in which the first ones are full at most once.
            let step = passed.min(1024);
            passed -= step;
            let mut is_full = 0;
            for i in 0..4 {
                let timer = &mut self.timers[i];
                if timer.control & 0x80 == 0 {
                    is_full = 0;
                    continue;
                }
                let steps = if i > 0 && timer.control & 4 != 0 {
                    is_full
                } else {
                    let divider = [1, 64, 256, 1024][timer.control as usize & 3];
                    timer.rest += step;
                    let steps = timer.rest / divider;
                    timer.rest %= divider;
                    steps as u32
                };
                timer.count += steps;
                is_full = 0;
                while timer.count > 0xFFFF {
                    timer.count = timer.count - 0x1_0000 + u32::from(timer.reload);
                    is_full += 1;
                }
                if is_full > 0 && timer.control & 0x40 != 0 {
                    self.flag(8 << i);
                }
            }
        }
    }

    /// Something happens on its own.
    fn event(&mut self) {
        self.run_timers();
        if self.disk_at.is_some_and(|at| at <= self.cycles) {
            self.disk_at = None;
            self.serve_disk();
        }
        let start = self.cycles / LINE * LINE;
        let line = (self.cycles / LINE % u64::from(LINES)) as u32;
        let is_line_end = self.cycles - start >= LINE_END;
        let status = get(&self.io, 4, 2);
        if line != self.line {
            self.line = line;
            self.is_line_end = false;
            let wanted = status >> 8 | (status & 0x80) << 1;
            if line == wanted && status & 0x20 != 0 {
                self.flag(IRQ_VCOUNT);
            }
            if line == 192 {
                self.frames += 1;
                if status & 8 != 0 {
                    self.flag(IRQ_VBLANK);
                }
            }
        }
        if is_line_end && !self.is_line_end {
            self.is_line_end = true;
            if status & 0x10 != 0 {
                self.flag(IRQ_HBLANK);
            }
        }
        let next = if is_line_end {
            start + LINE
        } else {
            start + LINE_END
        };
        self.next_event = self.disk_at.map_or(next, |at| next.min(at));
    }

    pub fn pass(&mut self, cycles: u64) {
        self.cycles += cycles;
        if self.is_waiting {
            self.cycles = self.cycles.max(self.next_event);
        }
        if self.cycles >= self.next_event {
            self.event();
        }
        if self.is_waiting && get(&self.io, 0x210, 4) & get(&self.io, 0x214, 4) != 0 {
            self.is_waiting = false;
        }
    }

    // ---- The memory ----

    fn map_vram(&mut self) {
        const KB: u32 = 1024;
        let mut map = vec![None; 0x8A_4000 / 0x4000];
        let banks = [
            (0x240, 0, 128),
            (0x241, 0x2_0000, 128),
            (0x242, 0x4_0000, 128),
            (0x243, 0x6_0000, 128),
            (0x244, 0x8_0000, 64),
            (0x245, 0x9_0000, 16),
            (0x246, 0x9_4000, 16),
            (0x248, 0x9_8000, 32),
            (0x249, 0xA_0000, 16),
        ];
        for (number, (register, first, len)) in banks.into_iter().enumerate() {
            let value = u32::from(self.io[register]);
            let (kind, place) = (value & 7, value >> 3 & 3);
            let small = (place & 1) * 0x4000 + (place >> 1) * 0x1_0000;
            let at = match (number, kind) {
                _ if value & 0x80 == 0 => continue,
                (_, 0) => 0x80_0000 + first,
                (0..=3, 1) => place * 0x2_0000,
                (0 | 1, 2) => 0x40_0000 + (place & 1) * 0x2_0000,
                (2, 4) => 0x20_0000,
                (3, 4) => 0x60_0000,
                (4, 1) => 0,
                (4, 2) => 0x40_0000,
                (5 | 6, 1) => small,
                (5 | 6, 2) => 0x40_0000 + small,
                _ => panic!("bank {number} is used as {value:02x}"),
            };
            for i in 0..len * KB / 0x4000 {
                map[(at / 0x4000 + i) as usize] = Some(first + i * 0x4000);
            }
        }
        self.vram_map = map;
    }

    fn vram_place(&self, at: u32) -> Option<usize> {
        let offset = at & 0xFF_FFFF;
        let offset = match offset >> 20 {
            0 | 1 => offset & 0x7_FFFF,
            2 | 3 => 0x20_0000 | offset & 0x1_FFFF,
            4 | 5 => 0x40_0000 | offset & 0x3_FFFF,
            6 | 7 => 0x60_0000 | offset & 0x1_FFFF,
            _ => offset,
        };
        let first = (*self.vram_map.get(offset as usize / 0x4000)?)?;
        Some((first + offset % 0x4000) as usize)
    }

    fn read_bus(&mut self, at: u32, len: usize) -> u32 {
        let offset = at as usize;
        match at >> 24 {
            2 => get(&self.main, self.at(offset), len),
            3 => get(&self.shared, offset & 0x7FFF, len),
            4 => self.read_io(at, len),
            5 => get(&self.palette, offset & 0x7FF, len),
            6 => match self.vram_place(at) {
                Some(place) => get(&self.vram, place, len),
                None => {
                    self.nowhere += 1;
                    0
                }
            },
            7 => get(&self.sprites, offset & 0x7FF, len),
            _ => {
                self.nowhere += 1;
                0
            }
        }
    }

    fn write_bus(&mut self, at: u32, len: usize, value: u32) {
        let offset = at as usize;
        match at >> 24 {
            2 => {
                let at = self.at(offset);
                put(&mut self.main, at, len, value);
            }
            3 => put(&mut self.shared, offset & 0x7FFF, len, value),
            4 => self.write_io(at, len, value),
            // These do not take single bytes.
            5..=7 if len == 1 => self.nowhere += 1,
            5 => put(&mut self.palette, offset & 0x7FF, len, value),
            6 => match self.vram_place(at) {
                Some(place) => put(&mut self.vram, place, len, value),
                None => self.nowhere += 1,
            },
            7 => put(&mut self.sprites, offset & 0x7FF, len, value),
            _ => self.nowhere += 1,
        }
    }

    fn read_io(&mut self, at: u32, len: usize) -> u32 {
        let offset = at as usize & 0xFF_FFFF;
        match offset {
            4..8 => {
                let status = get(&self.io, 4, 2) & 0xFFF8
                    | u32::from((192..262).contains(&self.line))
                    | u32::from(self.is_line_end) << 1;
                let both = status | self.line << 16;
                both >> ((offset - 4) * 8) & (u32::MAX >> (32 - len * 8))
            }
            0x100..0x110 => {
                self.run_timers();
                let timer = self.timers[(offset - 0x100) / 4];
                let both = timer.count | u32::from(timer.control) << 16;
                both >> ((offset & 3) * 8) & (u32::MAX >> (32 - len * 8))
            }
            0x130 => self.keys.into(),
            // Nothing has been received.
            0x184 => 1 << 8 | 1,
            _ if offset < 0x1_0000 => get(&self.io, offset, len),
            _ => 0,
        }
    }

    fn write_io(&mut self, at: u32, len: usize, value: u32) {
        let offset = at as usize & 0xFF_FFFF;
        match offset {
            0xFF_FA10 => {
                let first = self.at(value as usize);
                let text = self.main[first..].split(|byte| *byte == 0).next().unwrap();
                self.log
                    .push(String::from_utf8_lossy(text).trim_end().to_owned());
            }
            0x100..0x110 => {
                self.run_timers();
                for i in (0..len).step_by(2) {
                    let half = (value >> (i * 8)) as u16;
                    let timer = &mut self.timers[(offset + i - 0x100) / 4];
                    if (offset + i) & 2 == 0 {
                        timer.reload = half;
                    } else {
                        if half & !timer.control & 0x80 != 0 {
                            timer.count = timer.reload.into();
                            timer.rest = 0;
                        }
                        timer.control = half;
                    }
                }
            }
            0x180 => {
                if value & 1 << 13 != 0 {
                    self.call();
                }
            }
            // Writing a flag clears it.
            0x214 => {
                let flags = get(&self.io, 0x214, 4) & !value;
                put(&mut self.io, 0x214, 4, flags);
            }
            0x4000.. => {}
            _ => {
                put(&mut self.io, offset, len, value);
                if (0x240..0x24A).contains(&offset) {
                    self.map_vram();
                }
            }
        }
    }

    /// Regions as the processor sees them.
    fn page(&mut self, at: u32) -> Page {
        let number = at >> 12;
        let place = number as usize % self.pages.len();
        if self.pages[place].is_known && self.pages[place].tag == number {
            return self.pages[place];
        }
        let mut page = Page {
            tag: number,
            is_known: true,
            ..Page::default()
        };
        let found = (0..8).rev().find(|i| {
            let region = self.regions[*i];
            let bits = (region >> 1 & 31) + 1;
            region & 1 != 0 && (bits > 31 || at >> bits == (region & !0xFFF) >> bits)
        });
        if let Some(i) = found {
            for kind in 0..2 {
                page.rights[kind] = (self.rights[kind] >> (i * 4) & 15) as u8;
                page.is_cached[kind] = self.cached[kind] >> i & 1 != 0;
            }
        }
        self.pages[place] = page;
        page
    }

    fn allows(rights: u8, kind: Kind, is_user: bool) -> bool {
        let is_write = kind == Kind::Write;
        match rights {
            1 => !is_user,
            2 => !is_user || !is_write,
            3 => true,
            5 => !is_user && !is_write,
            6 => !is_write,
            _ => false,
        }
    }

    /// Where the address is in one of the two fast memories.
    fn fast(&mut self, at: u32, kind: Kind) -> Option<(&mut Vec<u8>, usize)> {
        let len = |register: u32| 512_u64 << (register >> 1 & 31);
        if self.control & 1 << 18 != 0 && u64::from(at) < len(self.tcm[1]) {
            return Some((&mut self.itcm, at as usize & 0x7FFF));
        }
        let first = self.tcm[0] & !0xFFF;
        let is_data = self.control & 1 << 16 != 0
            && kind != Kind::Code
            && at >= first
            && u64::from(at - first) < len(self.tcm[0]);
        is_data.then(|| (&mut self.dtcm, (at - first) as usize & 0x3FFF))
    }

    pub fn read(&mut self, at: u32, len: usize, is_user: bool, kind: Kind) -> Result<u32, Refused> {
        let at = at & !(len as u32 - 1);
        let mut is_cached = false;
        if self.control & 1 != 0 {
            let page = self.page(at);
            let which = usize::from(kind == Kind::Code);
            if !Self::allows(page.rights[which], kind, is_user) {
                return Err(Refused);
            }
            let bit = if kind == Kind::Code { 12 } else { 2 };
            is_cached = page.is_cached[which] && self.control >> bit & 1 != 0;
        }
        if let Some((memory, place)) = self.fast(at, kind) {
            return Ok(get(memory, place, len));
        }
        if !is_cached {
            return Ok(self.read_bus(at, len));
        }
        let inside = at as usize % 32;
        let now = self.read_bus(at, len);
        let cache = if kind == Kind::Code {
            &mut self.code_cache
        } else {
            &mut self.data_cache
        };
        if let Some(way) = cache.find(at) {
            let value = get(&way.bytes, inside, len);
            if value != now {
                let what = if kind == Kind::Code { "code" } else { "data" };
                self.stale.push(format!(
                    "{what} at {at:08x}: {value:x} and not {now:x}, by {:08x}",
                    self.pc
                ));
            }
            return Ok(value);
        }
        self.cycles += 20;
        let mut bytes = [0; 32];
        for i in (0..32).step_by(4) {
            let word = self.read_bus((at & !31) + i as u32, 4);
            put(&mut bytes, i, 4, word);
        }
        let cache = if kind == Kind::Code {
            &mut self.code_cache
        } else {
            &mut self.data_cache
        };
        cache.fill(at, bytes);
        Ok(now)
    }

    pub fn write(&mut self, at: u32, len: usize, value: u32, is_user: bool) -> Result<(), Refused> {
        let at = at & !(len as u32 - 1);
        if self.control & 1 != 0 {
            let rights = self.page(at).rights[0];
            if !Self::allows(rights, Kind::Write, is_user) {
                return Err(Refused);
            }
        }
        if let Some((memory, place)) = self.fast(at, Kind::Write) {
            put(memory, place, len, value);
            return Ok(());
        }
        if self.control >> 2 & 1 != 0
            && let Some(way) = self.data_cache.find(at)
        {
            put(&mut way.bytes, at as usize % 32, len, value);
        }
        self.write_bus(at, len, value);
        Ok(())
    }

    // ---- The coprocessor ----

    pub fn set_system(&mut self, register: u32, second: u32, number: u32, value: u32) {
        match (register, second, number) {
            (1, 0, 0) => self.control = value,
            (2, 0, 0) => self.cached[0] = value,
            (2, 0, 1) => self.cached[1] = value,
            (3, 0, 0) => {}
            (5, 0, 2) => self.rights[0] = value,
            (5, 0, 3) => self.rights[1] = value,
            (6, 0..=7, 0) => self.regions[second as usize] = value,
            (7, 0, 4) | (7, 8, 2) => self.is_waiting = true,
            (7, 5, 0) => self.code_cache.forget_all(),
            (7, 5, 1) => {
                self.code_cache
                    .find(value)
                    .into_iter()
                    .for_each(|way| way.is_full = false);
            }
            (7, 6, 0) => self.data_cache.forget_all(),
            (7, 6, 1) => {
                self.data_cache
                    .find(value)
                    .into_iter()
                    .for_each(|way| way.is_full = false);
            }
            (7, 10, 4) => {}
            (9, 1, 0) => self.tcm[0] = value,
            (9, 1, 1) => self.tcm[1] = value,
            _ => panic!("coprocessor register {register} {second} {number}"),
        }
        if register != 7 {
            self.pages.iter_mut().for_each(|page| page.is_known = false);
        }
    }
}
