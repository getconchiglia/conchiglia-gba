//! Where the time goes. Only with the feature `measure`, which writes a report to the card: see
//! docs/TESTING.md.
//!
//! A timer that the game does not use runs all the time. Whenever something else begins, what
//! has passed counts for what went on until then.

use crate::hardware::{self, TIMERS, read16, write8, write16};
use crate::{Global, boot, game, irq, other};
use core::fmt::Write;
use core::mem::replace;
use gba_core::cpu::Regs;
use gba_core::ipc::{REPORT, REPORT_LEN, ROM};

/// What can go on.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Game,
    /// The game touched memory that is not there.
    Memory,
    /// It jumped to the cartridge, or came back from an interruption.
    Jump,
    Bios,
    Marked,
    /// The console wanted something: the picture, the sound, the timers.
    Interrupt,
    Card,
    /// The game waits for the next picture, or for something else.
    Rest,
    Report,
}
const KINDS: usize = 9;
const NAMES: [&str; KINDS] = [
    "game", "memory", "jumps", "bios", "marked", "interr", "card", "rest", "report",
];

/// How many cycles of the bus a tick has, and how long it is in thousandths of a microsecond.
const DIVIDER: u16 = 1;
const TICK: u64 = 1910;

/// Pictures between two rows of the report, and until the first report.
const ROW: u32 = 600;
const FIRST: u32 = 120;
const ROWS: usize = 40;
const REGISTERS: usize = 0x200;

#[derive(Clone, Copy)]
struct Row {
    frames: u32,
    /// Pictures between which the game never waited.
    busy: u32,
    spent: [u32; KINDS],
}
const NEW: Row = Row {
    frames: 0,
    busy: 0,
    spent: [0; KINDS],
};

struct Now {
    /// The register of the timer, or 0 if the game needs all of them.
    clock: usize,
    last: u16,
    kind: Kind,
    has_rested: bool,
    is_due: bool,
    row: Row,
    /// The same as in the row, when the last picture ended.
    before: [u32; KINDS],
    counts: [u32; KINDS],
    longest: [u16; KINDS],
    /// How often the game touched each part of the memory.
    parts: [u32; 16],
}

#[unsafe(link_section = ".dtcm")]
static NOW: Global<Now> = Global::new(Now {
    clock: 0,
    last: 0,
    kind: Kind::Game,
    has_rested: false,
    is_due: false,
    row: NEW,
    before: [0; KINDS],
    counts: [0; KINDS],
    longest: [0; KINDS],
    parts: [0; 16],
});

struct Past {
    /// Timers that the game has turned on, a bit for each.
    taken: u32,
    frames: u32,
    busy: u32,
    spent: [u64; KINDS],
    /// Only during pictures without rest.
    busy_spent: [u64; KINDS],
    late: u32,
    rows: [Row; ROWS],
    row_count: usize,
    crash: Option<(&'static str, [u32; 6])>,
    said: [u8; 2048],
    said_len: usize,
    good: u32,
    /// How long it takes to measure once, in tenths of a cycle of the processor.
    cost: u32,
}

static PAST: Global<Past> = Global::new(Past {
    taken: 0,
    frames: 0,
    busy: 0,
    spent: [0; KINDS],
    busy_spent: [0; KINDS],
    late: 0,
    rows: [NEW; ROWS],
    row_count: 0,
    crash: None,
    said: [0; 2048],
    said_len: 0,
    good: 0,
    cost: 0,
});

/// How often each register was read and written.
#[unsafe(link_section = ".dtcm")]
static TOUCHED: Global<[[u32; REGISTERS]; 2]> = Global::new([[0; REGISTERS]; 2]);

pub fn start() {
    choose_clock();
    // What all of this takes, so that it can be subtracted.
    const TIMES: u32 = 1000;
    let clock = NOW.get().clock;
    let before = read16(clock);
    for _ in 0..TIMES {
        enter(Kind::Memory);
        touch(0x0800_0000, false);
        leave_or_report();
    }
    let passed = read16(clock).wrapping_sub(before);
    PAST.get().cost = u32::from(passed) * 128 * 10 / TIMES;
    let now = NOW.get();
    (now.row, now.counts, now.longest) = (NEW, [0; KINDS], [0; KINDS]);
    now.before = [0; KINDS];
    now.parts = [0; 16];
}

/// The last timer that is free.
fn choose_clock() {
    let taken = PAST.get().taken;
    let free = (0..4).rev().find(|i| taken >> i & 1 == 0);
    let now = NOW.get();
    now.clock = free.map_or(0, |i| TIMERS + i * 4);
    now.last = 0;
    if now.clock != 0 {
        write16(now.clock + 2, 0);
        write16(now.clock, 0);
        write16(now.clock + 2, 1 << 7 | DIVIDER);
    }
}

/// The game writes to a timer. Returns whether that is ours, and has to be left alone.
pub fn is_ours(number: usize, is_on: bool) -> bool {
    let is_clock = NOW.get().clock == TIMERS + number * 4;
    if is_on {
        PAST.get().taken |= 1 << number;
        if is_clock {
            lap();
            choose_clock();
        }
    }
    is_clock && !is_on
}

#[inline(always)]
fn lap() {
    let now = NOW.get();
    if now.clock == 0 {
        return;
    }
    let time = read16(now.clock);
    let passed = time.wrapping_sub(replace(&mut now.last, time));
    let kind = now.kind as usize;
    now.row.spent[kind] += u32::from(passed);
    now.longest[kind] = now.longest[kind].max(passed);
}

/// The game has stopped for this.
#[inline(always)]
pub fn enter(kind: Kind) {
    lap();
    let now = NOW.get();
    now.kind = kind;
    now.counts[kind as usize] += 1;
}

/// The game goes on.
#[inline(always)]
pub fn leave() {
    lap();
    NOW.get().kind = Kind::Game;
}

/// The same, where there is time to write the report.
#[inline(always)]
pub fn leave_or_report() {
    if NOW.get().is_due {
        NOW.get().is_due = false;
        within(Kind::Report, || irq::with_interrupts(report));
    }
    leave();
}

/// Something else goes on for a while.
#[inline(always)]
pub fn within<T>(kind: Kind, work: impl FnOnce() -> T) -> T {
    lap();
    let outer = replace(&mut NOW.get().kind, kind);
    NOW.get().counts[kind as usize] += 1;
    if kind == Kind::Rest {
        NOW.get().has_rested = true;
    }
    let result = work();
    lap();
    NOW.get().kind = outer;
    result
}

#[inline(always)]
pub fn touch(at: u32, is_write: bool) {
    NOW.get().parts[(at >> 24 & 15) as usize] += 1;
    let offset = (at & 0xFF_FFFF) as usize / 2;
    if at >> 24 == 4 && offset < REGISTERS {
        TOUCHED.get()[usize::from(is_write)][offset] += 1;
    }
}

/// Something about the picture was done so many lines after it should have been.
pub fn late(lines: u32) {
    PAST.get().late = PAST.get().late.max(lines);
}

pub fn on_picture_end() {
    let (now, past) = (NOW.get(), PAST.get());
    let is_busy = !replace(&mut now.has_rested, false);
    now.row.frames += 1;
    now.row.busy += u32::from(is_busy);
    past.frames += 1;
    past.busy += u32::from(is_busy);
    let before = replace(&mut now.before, now.row.spent);
    if is_busy {
        for (i, sum) in past.busy_spent.iter_mut().enumerate() {
            *sum += u64::from(now.row.spent[i] - before[i]);
        }
    }
    now.is_due |= past.frames == FIRST;
    if now.row.frames == ROW {
        let row = replace(&mut now.row, NEW);
        now.before = [0; KINDS];
        for (sum, spent) in past.spent.iter_mut().zip(row.spent) {
            *sum += u64::from(spent);
        }
        past.rows[past.row_count % ROWS] = row;
        past.row_count += 1;
        now.is_due = true;
    }
}

/// What the test games say.
pub fn said(text: &str) {
    let past = PAST.get();
    if text.starts_with("@@ ok") {
        past.good += 1;
        return;
    }
    for byte in text.trim_start_matches("@@ ").bytes().chain([b'\n']) {
        if past.said_len < past.said.len() {
            past.said[past.said_len] = byte;
            past.said_len += 1;
        }
    }
    if text == "@@ END" {
        NOW.get().is_due = true;
    }
}

pub fn crash(reason: &'static str, regs: &Regs) {
    PAST.get().crash = Some((reason, game::describe(regs).map(|(_, value)| value)));
    report();
}

struct Page(usize);

impl Write for Page {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        for byte in text.bytes() {
            if self.0 < REPORT_LEN - 1 {
                write8(REPORT + self.0, byte);
                self.0 += 1;
            }
        }
        Ok(())
    }
}

/// A part of a whole in tenths of a hundredth.
struct Share(u64, u64);

impl core::fmt::Display for Share {
    fn fmt(&self, to: &mut core::fmt::Formatter) -> core::fmt::Result {
        let share = (self.0 * 1000 / self.1.max(1)) as u32;
        write!(to, "{:4}.{}", share / 10, share % 10)
    }
}

/// Writes all of it anew, and asks the ARM7 to bring it to the card.
pub fn report() {
    let mut page = Page(0);
    let _ = write_report(&mut page);
    while page.0 < REPORT_LEN - 1 {
        write8(REPORT + page.0, b' ');
        page.0 += 1;
    }
    write8(REPORT + page.0, b'\n');
    hardware::drain_writes();
    other::has_report();
}

fn write_report(page: &mut Page) -> core::fmt::Result {
    let (now, past, boot) = (NOW.get(), PAST.get(), boot());
    let letter = |i: usize| match hardware::read8(ROM + i) {
        byte @ b' '..=b'~' => char::from(byte),
        _ => ' ',
    };
    writeln!(page, "Conchiglia GBA {}", env!("CARGO_PKG_VERSION"))?;
    write!(page, "game: ")?;
    (0xA0..0xB0).try_for_each(|i| page.write_char(letter(i)))?;
    writeln!(page, " version {}", hardware::read8(ROM + 0xBC))?;
    let console = if boot.is_dsi != 0 { "DSi" } else { "DS" };
    let (len, here) = (boot.rom_len >> 10, boot.rom_here >> 10);
    writeln!(page, "console: {console}, {here} of {len} KB in memory")?;
    let copies = crate::far::count();
    writeln!(page, "code from the rest: {copies} copies")?;
    writeln!(
        page,
        "save: {:?}, {} KB",
        gba_core::save::Kind::from_number(boot.save_kind),
        boot.save_len >> 10
    )?;
    if let Some((reason, values)) = past.crash {
        writeln!(page, "CRASH: {reason} {values:08x?}")?;
    }
    writeln!(
        page,
        "pictures: {}, without rest: {}",
        past.frames, past.busy
    )?;
    writeln!(page, "late by at most {} lines", past.late)?;
    let cost = past.cost;
    writeln!(
        page,
        "to measure takes {}.{} cycles each time",
        cost / 10,
        cost % 10
    )?;
    if now.clock == 0 {
        writeln!(page, "the game needs all timers: the times are missing")?;
    }

    let spent: [u64; KINDS] = core::array::from_fn(|i| past.spent[i] + u64::from(now.row.spent[i]));
    let all = spent.iter().sum();
    let all_busy = past.busy_spent.iter().sum();
    writeln!(
        page,
        "\n         share   busy      times   each us  longest us"
    )?;
    for (i, name) in NAMES.into_iter().enumerate() {
        let times = now.counts[i];
        let busy = Share(past.busy_spent[i], all_busy);
        write!(page, "{name:7} {} {busy}", Share(spent[i], all))?;
        // The game goes on after each of the others.
        if times > 0 {
            let each = (spent[i] * TICK / 100 / u64::from(times)) as u32;
            let longest = (u64::from(now.longest[i]) * TICK / 1000) as u32;
            write!(
                page,
                " {times:10} {:7}.{} {longest:11}",
                each / 10,
                each % 10
            )?;
        }
        writeln!(page)?;
    }
    write!(page, "\nparts of the memory:")?;
    for (i, count) in now
        .parts
        .iter()
        .enumerate()
        .filter(|(_, count)| **count > 0)
    {
        write!(page, " {i:x}: {count}")?;
    }
    for (name, counts) in ["read", "written"].into_iter().zip(TOUCHED.get()) {
        write!(page, "\nregisters {name}:")?;
        let mut limit = (u32::MAX, 0);
        for _ in 0..12 {
            // The next smaller one.
            let each = counts.iter().enumerate().map(|(i, count)| (*count, i));
            let Some(most) = each.filter(|it| it.0 > 0 && *it < limit).max() else {
                break;
            };
            write!(page, " {:x}: {}", most.1 * 2, most.0)?;
            limit = most;
        }
    }
    if past.said_len > 0 {
        let good = past.good;
        writeln!(page, "\n\nsaid by the game, besides {good} times ok:")?;
        page.write_str(core::str::from_utf8(&past.said[..past.said_len]).unwrap_or("?"))?;
    }

    // The newest first, since the oldest may not fit.
    write!(page, "\n\nsecond busy")?;
    NAMES
        .iter()
        .try_for_each(|name| write!(page, " {name:>6}"))?;
    for i in (past.row_count.saturating_sub(ROWS)..past.row_count).rev() {
        let row = &past.rows[i % ROWS];
        write!(page, "\n{:6} {:4}", (i + 1) * 10, row.busy)?;
        let all = row.spent.iter().map(|spent| u64::from(*spent)).sum();
        for spent in row.spent {
            write!(page, " {}", Share(spent.into(), all))?;
        }
    }
    page.write_char('\n')
}
