//! The picture.
//!
//! The first picture unit of the DS draws that of the GBA in its top left corner. At the same
//! time it is written to memory, and the second unit shows it one frame later, as large as the
//! screen or in the middle of it. The screen of the first unit stays dark.

use crate::hardware::{
    self, BG2_AFFINE, BG2CNT, DISPCAPCNT, DISPCNT, DISPSTAT, KEYINPUT, MASTER_BRIGHT, POWCNT,
    SECOND, VCOUNT, VRAMCNT, copy, copy_picture, fill, read16, read32, write8, write16, write32,
};
use crate::{Global, audio, boot, dma, entry, io, irq, measure, other};
use gba_core::ipc::{BELOW, LEFT, Y, are_held};
use gba_core::lcd::{self, DS_LINES, GBA_LINE, Slant, slant, slant_start};
use gba_core::view::{self, View};

/// Held for two seconds, these leave the game: L, R, Down and B.
const LEAVE: u16 = 1 << 9 | 1 << 8 | 1 << 7 | 1 << 1;
const LEAVE_FRAMES: u32 = 120;
/// Set while the console is closed, among the buttons that the GBA does not have.
const LID: u32 = 1 << 7;

/// The banks of the memory: one that is written, and those that the units see.
const BANK_MINE: u8 = 0x80;
const BANK_SECOND: u8 = 0x84;
const E_BACKGROUND: u8 = 0x81;
const F_BACKGROUND: u8 = 0x91;
const F_SPRITES: u8 = 0x82;
const G_SPRITES: u8 = 0x8A;
const B_BACKGROUND: u8 = 0x89;
/// Where the copies of pictures made of points go.
const COPY: usize = 0x0602_0000;
const COPY_BASE: u16 = 8 << 8;
const COPY_LEN: usize = 0x2_0000;

/// A layer made of points, 256 by 256.
const POINTS: u16 = 1 << 14 | 1 << 7;
const COLORS_15: u16 = 1 << 2;
const WRAPS: u16 = 1 << 13;

/// There is something to do at least every so many lines.
const STEP: u32 = 8;

const HAS_VBLANK: u16 = 1 << 3;
const HAS_HBLANK: u16 = 1 << 4;
const HAS_VCOUNT: u16 = 1 << 5;

/// How a picture made of points reaches the screen.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    /// There are tiles.
    None,
    /// From where the game draws it.
    Direct,
    /// From a copy.
    Copy(u16),
}

struct Video {
    control: u16,
    status: u16,
    /// The line of the DS for the one that the game waits for.
    wanted: Option<u32>,
    /// The next line at which there is something to do.
    next: u32,
    /// Where the sprites begin in the memory of the GBA.
    sprites: u32,
    way: Way,
    is_second: bool,
    is_still: bool,
    is_small: bool,
    /// The size has changed since the last picture.
    is_new: bool,
    /// What the ARM7 said about the buttons at the end of the last picture.
    keys: u32,
    was_sizing: bool,
    leaving: u32,
    /// The last line of the GBA whose end the game has seen.
    ended: u8,
}

#[unsafe(link_section = ".dtcm")]
static VIDEO: Global<Video> = Global::new(Video {
    control: 0,
    status: 0,
    wanted: None,
    next: 0,
    sprites: 0,
    way: Way::None,
    is_second: false,
    is_still: false,
    is_small: false,
    is_new: true,
    keys: u32::MAX,
    was_sizing: false,
    leaving: 0,
    ended: 0,
});

/// Both units are on. The second one, which shows the picture, is on this screen.
fn choose_screen(is_below: bool) {
    write32(POWCNT, 0x0203 | u32::from(is_below) << 15);
}

pub fn start() {
    choose_screen(boot().screen != 0);
    write32(DISPCNT, 0);
    write32(DISPCNT + SECOND, 0);
    for bank in [0, 1, 2, 3, 4, 5, 6, 8, 9] {
        write8(VRAMCNT + bank, BANK_MINE);
    }
    fill(0x0680_0000, 0, 0xA_4000);
    write8(VRAMCNT, 0);
    write8(VRAMCNT + 1, B_BACKGROUND);
    write8(VRAMCNT + 4, E_BACKGROUND);
    write8(VRAMCNT + 5, F_SPRITES);
    write8(VRAMCNT + 6, G_SPRITES);
    fill(0x0500_0000, 0, 0x800);
    fill(0x0700_0000, 0, 0x800);

    write16(MASTER_BRIGHT, 2 << 14 | 16);
    // Up to 16, at which everything is white.
    write16(MASTER_BRIGHT + SECOND, 1 << 14 | boot().lighter as u16 * 2);
    let video = VIDEO.get();
    video.is_small = boot().is_small != 0;
    video.sprites = 0x1_0000;
    video.next = 0;
    set_match(0);
    show();
}

/// The second unit only shows the finished pictures. Half of them are a layer, the other half
/// are sprites, since each bank of the memory can only be one of the two. Only the tests do this
/// with the first unit.
fn set_size(unit: usize, view: &View) {
    let at = |register: usize| 0x0400_0000 + unit + register;
    write16(at(0x0E), POINTS | COLORS_15);
    set_layer_place(unit, view.step, view.start);
    for (register, [first, end]) in [(0x40, view.across), (0x44, view.down)] {
        write16(at(register), u16::from_be_bytes([first, end]));
    }
    write16(at(0x48), 0x3F);
    write16(at(0x4A), 0);
    write16(at(0x50), 0);
    // Those of the second unit come after the 128 of the first.
    let sprites = 0x0700_0000 + unit / 4;
    for (i, sprite) in view.sprites.iter().enumerate() {
        for (j, value) in sprite.iter().enumerate() {
            write16(sprites + i * 8 + j * 2, *value);
        }
    }
    // What is between the registers of the sprites says how they are enlarged.
    for (i, [across, down]) in view.turns.iter().enumerate() {
        for (j, value) in [*across, 0, 0, *down].into_iter().enumerate() {
            write16(sprites + i * 32 + j * 8 + 6, value);
        }
    }
}

fn set_layer_place(unit: usize, [across, down]: [u16; 2], [x, y]: [i32; 2]) {
    let at = |register: usize| 0x0400_0000 + unit + register;
    for (register, value) in [(0x30, across), (0x32, 0), (0x34, 0), (0x36, down)] {
        write16(at(register), value);
    }
    write32(at(0x38), x as u32);
    write32(at(0x3C), y as u32);
}

/// What a unit draws: the layer or the sprites, only inside the window.
const fn shown(is_sprites: bool) -> u32 {
    let what = if is_sprites { 1 << 12 } else { 1 << 11 };
    5 | 1 << 5 | what | 1 << 13 | 1 << 16
}

/// Where an address in the video memory of the GBA is in that of the DS.
#[inline(always)]
pub fn place(at: u32) -> usize {
    let mut at = at & 0x1_FFFF;
    if at >= 0x1_8000 {
        // It repeats, but the last part twice.
        at -= 0x8000;
    }
    if at < VIDEO.get().sprites {
        0x0600_0000 + at as usize
    } else {
        0x0640_0000 - 0x1_0000 + at as usize
    }
}

#[inline(always)]
pub fn is_background(at: u32) -> bool {
    at & 0x1_FFFF < VIDEO.get().sprites
}

pub fn set_control(value: u16) {
    let video = VIDEO.get();
    let before = core::mem::replace(&mut video.control, value);
    let is_bitmap = lcd::is_bitmap(value);
    if is_bitmap != lcd::is_bitmap(before) {
        // A picture made of points needs more memory for itself, and less for the sprites.
        video.sprites = if is_bitmap { 0x1_4000 } else { 0x1_0000 };
        write8(
            VRAMCNT + 5,
            if is_bitmap { F_BACKGROUND } else { F_SPRITES },
        );
        entry::set_last_region(if is_bitmap {
            entry::MORE_VRAM
        } else {
            entry::PALETTE
        });
    }
    if is_bitmap || lcd::is_bitmap(before) {
        choose_way();
    }
    write32(DISPCNT, lcd::control(value));
}

/// How the third layer gets on the screen, when it is made of points or was until now.
fn choose_way() {
    let video = VIDEO.get();
    let given = io::written(0x0C);
    let mode = video.control & 7;
    let is_plain = [0x100, 0, 0, 0x100, 0, 0, 0, 0]
        .iter()
        .enumerate()
        .all(|(i, value)| io::written(0x20 + i * 2) == *value);
    let way = match mode {
        4 if is_plain => Way::Direct,
        3..=5 => Way::Copy(mode),
        _ => Way::None,
    };
    let before = core::mem::replace(&mut video.way, way);
    let is_frame_2 = mode >= 4 && video.control & 0x10 != 0;
    let shared = given & 0x43;
    match way {
        Way::None => {
            write16(BG2CNT, lcd::layer(2, given));
            write_affine();
        }
        Way::Direct => {
            let base = (u16::from(is_frame_2) * 2) << 8;
            write16(BG2CNT, shared | POINTS | WRAPS | base);
            let Slant { a, b, c, d } = slant(240);
            for (i, value) in [a, b, c, d].into_iter().enumerate() {
                write16(BG2_AFFINE + i * 2, value as u16);
            }
            // In the middle of the picture, this counts from the next line on.
            let line: u32 = read16(VCOUNT).into();
            begin_direct(if line < lcd::HEIGHT { line + 1 } else { 0 });
        }
        Way::Copy(mode) => {
            let colors = if mode == 4 { 0 } else { COLORS_15 };
            write16(BG2CNT, shared | POINTS | COPY_BASE | colors);
            if before != way {
                fill(COPY, 0, COPY_LEN);
            }
            write_affine();
        }
    }
}

/// Where the second of two pictures begins, in the part that the layer shows.
fn begin_direct(line: u32) {
    let is_frame_2 = VIDEO.get().control & 0x10 != 0;
    let first = if is_frame_2 { 0x2000 } else { 0 };
    let (x, y) = slant_start(first + line * 240);
    write32(BG2_AFFINE + 8, x as u32);
    write32(BG2_AFFINE + 12, y as u32);
}

fn write_affine() {
    for i in 0..4 {
        write32(BG2_AFFINE + i * 4, io::written32(0x20 + i * 4));
    }
}

/// The game has changed how the third layer is turned.
#[inline(always)]
pub fn set_affine() {
    if VIDEO.get().way == Way::None {
        write_affine();
    } else {
        choose_way();
    }
}

#[inline(always)]
pub fn set_layer(number: usize, value: u16) {
    if number == 2 && VIDEO.get().way != Way::None {
        choose_way();
    } else {
        write16(0x0400_0008 + number * 2, lcd::layer(number, value));
    }
}

fn copy_frame() {
    let video = VIDEO.get();
    let Way::Copy(mode) = video.way else {
        if video.way == Way::Direct {
            begin_direct(0);
        }
        return;
    };
    let first = 0x0600_0000
        + if mode >= 4 && video.control & 0x10 != 0 {
            0xA000
        } else {
            0
        };
    match mode {
        3 => (0..160).for_each(|y| copy_picture(first + y * 480, COPY + y * 512, 480)),
        4 => (0..160).for_each(|y| copy(first + y * 240, COPY + y * 256, 240)),
        _ => (0..128).for_each(|y| copy_picture(first + y * 320, COPY + y * 512, 320)),
    }
}

#[inline(always)]
pub fn line() -> u16 {
    GBA_LINE[read16(VCOUNT) as usize % DS_LINES as usize].into()
}

pub fn status() -> u16 {
    let line = line();
    let status = VIDEO.get().status;
    let is_after = (160..227).contains(&line);
    let is_wanted = line == status >> 8;
    let is_line_end = read16(DISPSTAT) & 2;
    status & 0xFF38 | u16::from(is_after) | is_line_end | u16::from(is_wanted) << 2
}

pub fn set_status(value: u16) {
    let video = VIDEO.get();
    video.status = value & 0xFF38;
    video.wanted = lcd::ds_line((value >> 8).into()).filter(|_| value & HAS_VCOUNT != 0);
    // What comes next may be earlier now.
    let now = u32::from(read16(VCOUNT));
    let next = after(now);
    if distance(now, next) < distance(now, video.next) {
        video.next = next;
        set_match(next);
    }
    irq::choose();
}

pub fn wants_every_line() -> bool {
    VIDEO.get().status & HAS_HBLANK != 0 && irq::is_enabled(irq::HBLANK) || dma::wants_lines()
}

fn set_match(line: u32) {
    write16(
        DISPSTAT,
        1 << 3 | 1 << 4 | 1 << 5 | (line >> 8 << 7) as u16 | (line << 8) as u16,
    );
}

/// How many lines there are until the next time that it is this one.
#[inline(always)]
fn distance(from: u32, to: u32) -> u32 {
    if to > from {
        to - from
    } else {
        to + DS_LINES - from
    }
}

/// The next line after this one at which there is something to do.
fn after(line: u32) -> u32 {
    let regular = (line / STEP + 1) * STEP;
    let regular = if regular > 256 { 0 } else { regular };
    match VIDEO.get().wanted {
        Some(wanted) if distance(line, wanted) < distance(line, regular) => wanted,
        _ => regular,
    }
}

/// A line begins at which there is something to do.
pub fn on_line() {
    loop {
        let line = VIDEO.get().next;
        let now = u32::from(read16(VCOUNT));
        // It is still to come. Otherwise it is late, however long something else has taken.
        if line != now && distance(now, line) <= STEP {
            return;
        }
        measure!(late((now + DS_LINES - line) % DS_LINES));
        let next = after(line);
        VIDEO.get().next = next;
        set_match(next);
        if line.is_multiple_of(STEP) {
            audio::tick(if line == 0 { 7 } else { STEP });
        }
        if line == lcd::HEIGHT {
            on_picture_end();
        }
        let video = VIDEO.get();
        if video.wanted == Some(line) {
            irq::raise(irq::VCOUNT);
        }
    }
}

#[inline(always)]
pub fn other_keys() -> u32 {
    VIDEO.get().keys
}

/// The game sees that the picture is complete.
fn on_picture_end() {
    measure!(on_picture_end());
    if !VIDEO.get().is_still {
        copy_frame();
        dma::on_picture_end();
    }
    let video = VIDEO.get();
    if video.status & HAS_VBLANK != 0 {
        irq::raise(irq::VBLANK);
    }
    let mine = read16(KEYINPUT);
    if mine & LEAVE == 0 {
        video.leaving += 1;
        if video.leaving >= LEAVE_FRAMES {
            write16(MASTER_BRIGHT + SECOND, 2 << 14 | 16);
            other::leave();
        }
    } else {
        video.leaving = 0;
    }
    let keys = other::keys();
    video.keys = keys;
    choose_screen(keys & BELOW != 0);
    let is_sizing = are_held(keys, Y) && are_held(mine.into(), LEFT);
    if !core::mem::replace(&mut video.was_sizing, is_sizing) && is_sizing {
        (video.is_small, video.is_new) = (!video.is_small, true);
    }
    if keys & LID != 0 {
        sleep();
    }
}

/// While the console is closed, nothing goes on.
fn sleep() {
    audio::pause(true);
    while other::keys() & LID != 0 {
        hardware::wait();
        write32(hardware::IF, u32::MAX);
        hardware::drain_messages();
    }
    // What would have come meanwhile is not late.
    let next = after(read16(VCOUNT).into());
    VIDEO.get().next = next;
    set_match(next);
    audio::pause(false);
}

/// The picture of a line is complete.
#[inline(always)]
pub fn on_line_end() {
    // Both at the same time. If this comes late, the next line has already begun.
    let now = read32(DISPSTAT);
    let line = (now >> 16) as usize % DS_LINES as usize;
    let line = match line {
        _ if now & 2 != 0 => line,
        0 => DS_LINES as usize - 1,
        _ => line - 1,
    };
    if line < lcd::HEIGHT as usize {
        dma::on_line_end();
    }
    // Some lines of the GBA last for two of the DS.
    let video = VIDEO.get();
    let ended = GBA_LINE[line];
    if core::mem::replace(&mut video.ended, ended) != ended && video.status & HAS_HBLANK != 0 {
        irq::raise(irq::HBLANK);
    }
}

/// Shows the picture that has just been written, and begins to write the next.
pub fn show() {
    let video = VIDEO.get();
    if video.is_still {
        return;
    }
    if core::mem::take(&mut video.is_new) {
        let view = if video.is_small {
            &view::ORIGINAL
        } else {
            &view::FULL
        };
        set_size(SECOND, view);
    }
    video.is_second = !video.is_second;
    let is_second = video.is_second;
    let (c, d) = if is_second {
        (BANK_MINE, BANK_SECOND)
    } else {
        (BANK_SECOND, BANK_MINE)
    };
    write8(VRAMCNT + 2, c);
    write8(VRAMCNT + 3, d);
    write32(DISPCNT + SECOND, shown(is_second));
    // The next one goes to the other bank.
    let bank = if is_second { 2 } else { 3 };
    const _: () = assert!(view::BEFORE_LEN == 0x8000);
    write32(DISPCAPCNT, 16 | bank << 16 | 1 << 18 | 3 << 20 | 1 << 31);
}

/// Stops with an empty picture, on which something can be written: 256 by 192 points.
pub fn still() -> usize {
    VIDEO.get().is_still = true;
    write32(DISPCAPCNT, 0);
    write8(VRAMCNT + 2, BANK_SECOND);
    set_layer_place(SECOND, [0x100; 2], [-8 * 256, -16 * 256]);
    write32(DISPCNT + SECOND, 5 | 1 << 11 | 1 << 16);
    fill(0x0620_0000, 0, 0x1_8000);
    0x0620_0000
}

/// Where the last complete picture of the game is, for the tests.
#[cfg(feature = "trace")]
pub fn finished() -> usize {
    view::BEFORE_LEN
        + if VIDEO.get().is_second {
            0x0660_0000
        } else {
            0x0620_0000
        }
}

/// The last thing that a test does: nothing can go on after this. No emulator tells what the
/// second unit shows, so the first one does the same, and its picture is written to memory. This
/// happens for each size, once with the layer and once with the sprites. `see` gets both.
#[cfg(feature = "trace")]
pub fn show_sizes(mut see: impl FnMut(usize, usize, usize)) {
    const A: usize = 0x0680_0000;
    const B: usize = 0x0682_0000;
    const C: usize = 0x0684_0000;
    const D: usize = 0x0686_0000;
    const A_IS_WRITTEN: u32 = 16 | 3 << 20 | 1 << 31;
    let wait = || {
        while read16(VCOUNT) != 192 {}
        while read16(VCOUNT) == 192 {}
    };
    let is_second = VIDEO.get().is_second;
    wait();
    write32(DISPCNT, 0);
    write32(DISPCAPCNT, 0);
    for bank in 0..7 {
        write8(VRAMCNT + bank, BANK_MINE);
    }
    copy(if is_second { D } else { C }, B, 0x2_0000);
    copy(B, C, 0x2_0000);
    for bank in [0, 2] {
        write8(VRAMCNT + bank, BANK_MINE);
    }
    fill(0x0500_0000, 0, 2);
    fill(0x0700_0000, 1 << 9, 0x400);
    // As a layer, and as sprites, of the first unit.
    write8(VRAMCNT + 1, 0x82);
    write8(VRAMCNT + 2, 0x81);
    for (i, view) in [&view::FULL, &view::ORIGINAL].into_iter().enumerate() {
        set_size(0, view);
        for is_sprites in [false, true] {
            write32(DISPCNT, shown(is_sprites));
            write32(DISPCAPCNT, A_IS_WRITTEN);
            wait();
            wait();
            if !is_sprites {
                copy(A, D, 256 * 192 * 2);
            }
        }
        see(i, D, A);
    }
}
