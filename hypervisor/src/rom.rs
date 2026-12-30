//! The cartridge. As much of it as fits is in memory from the beginning. The rest comes from
//! the card in pieces, when the game reads it.

use crate::hardware::{copy, fill, forget, read16 as get16, read32 as get32};
use crate::{Global, boot, crash, far, irq, other};
use core::slice::from_raw_parts_mut;
use gba_core::cpu::Regs;
use gba_core::far::SLOT;
use gba_core::ipc::{HYPERVISOR, PIECE, ROM, SECTOR, SPARE, SPARE_END, locate, together};
use gba_core::patch;
use gba_core::rtc::{self, Clock};

/// The longest game has this many pieces.
const PIECES: usize = 32 * 1024 * 1024 / PIECE;
/// The places after the resident part, and those after the save.
const PLACES: usize = (HYPERVISOR - ROM) / PIECE;
const NONE: u16 = u16::MAX;
/// Where games find the cartridge, and where nothing comes any more that is not simply read:
/// the clock is before.
const FIRST: u32 = 0x0800_0000;
const PLAIN: u32 = 0x0800_0100;
/// As far as a call with 16 bits goes.
const REACH: usize = 4 * 1024 * 1024;
/// The places of a copy of code, and how many are never given to one.
const PLACES_OF_SLOT: usize = SLOT / PIECE;
const ALWAYS_PLACES: usize = 48;
const _: () = assert!(SLOT.is_multiple_of(PIECE));

struct Cartridge {
    /// How much is here, and how much there is.
    here: usize,
    len: usize,
    /// How many bytes follow [`PLAIN`] that are here.
    plain: u32,
    /// How much of what is here runs where it is.
    in_place: usize,
    has_clock: bool,
    /// Which piece was asked for last, and where it is.
    last: usize,
    last_place: usize,
    /// How many places there are after the resident part, and in all.
    first_places: usize,
    places: usize,
    /// How many at the beginning now belong to code.
    taken: usize,
    next: usize,
}

#[unsafe(link_section = ".dtcm")]
static CARTRIDGE: Global<Cartridge> = Global::new(Cartridge {
    here: 0,
    len: 0,
    plain: 0,
    in_place: 0,
    has_clock: false,
    last: 0,
    last_place: 0,
    first_places: 0,
    places: 0,
    taken: 0,
    next: 0,
});

/// Where each piece is, and which piece is in each place.
static PLACE_OF: Global<[u16; PIECES]> = Global::new([0; PIECES]);
static PIECE_IN: Global<[u16; PLACES]> = Global::new([0; PLACES]);
/// Whether something has been read there lately.
static IS_USED: Global<[bool; PLACES]> = Global::new([false; PLACES]);
static CLOCK: Global<Clock> = Global::new(Clock::new());
/// The card is being asked. An interruption must not ask too.
static IS_BUSY: Global<bool> = Global::new(false);

pub fn start() {
    let cartridge = CARTRIDGE.get();
    cartridge.here = boot().rom_here as usize;
    cartridge.len = boot().rom_len as usize;
    cartridge.plain = (cartridge.here as u32 & !3).saturating_sub(PLAIN - FIRST);
    // Nothing notices a call that leads out of the part that is here. So what could contain one
    // runs from a copy, unless that would be everything.
    cartridge.in_place = if cartridge.here < cartridge.len && cartridge.here > REACH {
        cartridge.here - REACH
    } else {
        cartridge.here
    };
    cartridge.has_clock = boot().has_clock != 0;
    cartridge.last = usize::MAX;
    far::start();
    PLACE_OF.get().fill(NONE);
    PIECE_IN.get().fill(NONE);
    let end = if boot().is_dsi != 0 {
        HYPERVISOR
    } else {
        // The same memory, where it is the first time.
        HYPERVISOR & 0x3F_FFFF | 0x0200_0000
    };
    cartridge.first_places = (end - (ROM + cartridge.here).next_multiple_of(PIECE)) / PIECE;
    let more = (SPARE_END - SPARE) / PIECE;
    cartridge.places = (cartridge.first_places + more).min(PLACES);
}

/// Where the code at this address is. Without it, the game ends here.
#[inline(always)]
pub fn place(at: u32) -> u32 {
    let offset = at as usize & 0x1FF_FFFF;
    if offset < CARTRIDGE.get().in_place {
        (ROM + offset) as u32
    } else {
        far::place(offset) as u32
    }
}

/// The address that the game knows for one where its code really is.
pub fn original(at: u32) -> u32 {
    let offset = (at as usize).wrapping_sub(ROM);
    let offset = if offset < CARTRIDGE.get().here {
        Some(offset)
    } else {
        far::offset(at as usize)
    };
    offset.map_or(at, |offset| FIRST + offset as u32)
}

pub fn len() -> usize {
    CARTRIDGE.get().len
}

/// The first of the places for code.
#[inline(always)]
pub fn first_slot() -> usize {
    (ROM + CARTRIDGE.get().here).next_multiple_of(PIECE)
}

/// Room for one more copy of code, which is kept.
pub fn take_slot() -> Option<usize> {
    let cartridge = CARTRIDGE.get();
    let first = cartridge.taken;
    let taken = first + PLACES_OF_SLOT;
    if taken > cartridge.first_places || taken + ALWAYS_PLACES > cartridge.places {
        return None;
    }
    for piece in &mut PIECE_IN.get()[first..taken] {
        if let Some(place) = PLACE_OF.get().get_mut(*piece as usize) {
            *place = NONE;
        }
        *piece = NONE;
    }
    cartridge.taken = taken;
    cartridge.next = cartridge.next.max(taken);
    cartridge.last = usize::MAX;
    Some(address(first))
}

/// Copies a part of the game. What follows its end is zero.
pub fn read(offset: usize, to: usize, len: usize) {
    let cartridge = CARTRIDGE.get();
    if offset + len <= cartridge.here {
        return copy(ROM + offset, to, len);
    }
    let there = cartridge
        .len
        .next_multiple_of(SECTOR)
        .saturating_sub(offset);
    let there = there.min(len);
    load(offset, to, there);
    fill(to + there, 0, len - there);
}

#[inline(always)]
fn is_clock(offset: usize) -> bool {
    offset.wrapping_sub(rtc::DATA as usize) < 6 && CARTRIDGE.get().has_clock
}

#[inline(always)]
pub fn read16(at: u32) -> u16 {
    let offset = at as usize & 0x1FF_FFFE;
    if offset < CARTRIDGE.get().here && !is_clock(offset) {
        return get16(ROM + offset);
    }
    read_elsewhere(at) as u16
}

#[inline(always)]
pub fn read32(at: u32) -> u32 {
    let offset = at as usize & 0x1FF_FFFC;
    if offset < CARTRIDGE.get().here && !is_clock(offset) {
        return get32(ROM + offset);
    }
    read_elsewhere(at) | read_elsewhere(at + 2) << 16
}

/// Where an address of the cartridge really is, if that is nothing but memory.
#[inline(always)]
pub fn plain(at: u32) -> Option<u32> {
    let is_plain = at.wrapping_sub(PLAIN) < CARTRIDGE.get().plain;
    is_plain.then(|| at.wrapping_sub(FIRST - ROM as u32))
}

/// The same, if up to so many bytes are read from there on.
pub fn plain_for(at: u32, len: usize) -> Option<u32> {
    let cartridge = CARTRIDGE.get();
    let end = (at.wrapping_sub(FIRST)) as usize + len;
    // Nobody reads beyond the end of the game.
    let is_here = cartridge.here == cartridge.len || end <= cartridge.here;
    plain(at).filter(|_| is_here)
}

/// Two bytes that are not simply here.
#[unsafe(link_section = ".itcm")]
#[inline(never)]
fn read_elsewhere(at: u32) -> u32 {
    let offset = at as usize & 0x1FF_FFFE;
    if is_clock(offset)
        && let Some(value) = CLOCK.get().read(offset as u32)
    {
        return value.into();
    }
    if crate::saves::is_eeprom(at) {
        // It is ready.
        return 1;
    }
    match span(at & !1) {
        Some((place, _)) => get16(place).into(),
        // Nothing answers, so the address is still there.
        None => at >> 1 & 0xFFFF,
    }
}

/// Only the clock can be written.
pub fn write(at: u32, value: u16) {
    let offset = at as usize & 0x1FF_FFFE;
    if is_clock(offset) {
        CLOCK.get().write(offset as u32, value, other::time);
    }
}

/// For an address of the cartridge where it really is.
pub fn span_here(at: usize) -> Option<(usize, usize)> {
    let end = ROM + CARTRIDGE.get().here;
    if at < end {
        Some((at, end - at))
    } else {
        far::rest(at).map(|len| (at, len))
    }
}

/// Where this part of the cartridge is, and how much follows it.
pub fn span(at: u32) -> Option<(usize, usize)> {
    let offset = at as usize & 0x1FF_FFFF;
    let cartridge = CARTRIDGE.get();
    if offset < cartridge.here {
        return Some((ROM + offset, cartridge.here - offset));
    }
    if offset >= cartridge.len {
        return None;
    }
    let (piece, inside) = (offset / PIECE, offset % PIECE);
    if piece != cartridge.last {
        cartridge.last_place = find(piece)?;
        CARTRIDGE.get().last = piece;
    }
    Some((CARTRIDGE.get().last_place + inside, PIECE - inside))
}

fn address(place: usize) -> usize {
    let cartridge = CARTRIDGE.get();
    if place < cartridge.first_places {
        (ROM + cartridge.here).next_multiple_of(PIECE) + place * PIECE
    } else {
        SPARE + (place - cartridge.first_places) * PIECE
    }
}

fn find(piece: usize) -> Option<usize> {
    let known = PLACE_OF.get()[piece];
    if known != NONE {
        IS_USED.get()[known as usize] = true;
        return Some(address(known as usize));
    }
    if *IS_BUSY.get() {
        // Asked during an interruption, while the game already waits for another piece.
        return None;
    }
    let cartridge = CARTRIDGE.get();
    // One that has not been used since the last time around, nor is being read.
    let kept = PLACE_OF.get().get(cartridge.last).copied().unwrap_or(NONE);
    let place = loop {
        let place = cartridge.next;
        cartridge.next = if place + 1 < cartridge.places {
            place + 1
        } else {
            cartridge.taken
        };
        if place != kept as usize && !core::mem::replace(&mut IS_USED.get()[place], false) {
            break place;
        }
    };
    let before = core::mem::replace(&mut PIECE_IN.get()[place], NONE);
    if before != NONE {
        PLACE_OF.get()[before as usize] = NONE;
    }
    // Whoever looks for the piece that was here must not find it.
    cartridge.last = usize::MAX;
    let to = address(place);
    load(piece * PIECE, to, PIECE);
    // SAFETY: the place belongs to this module, and is a multiple of 4 long.
    patch::mark(unsafe { from_raw_parts_mut(to as *mut u32, PIECE / 4) });
    PLACE_OF.get()[piece] = place as u16;
    PIECE_IN.get()[place] = piece as u16;
    IS_USED.get()[place] = true;
    Some(address(place))
}

/// Reads from the card, while everything else goes on.
fn load(offset: usize, to: usize, len: usize) {
    *IS_BUSY.get() = true;
    irq::with_interrupts(|| load_sectors(offset, to, len));
    *IS_BUSY.get() = false;
}

fn load_sectors(offset: usize, to: usize, len: usize) {
    let runs = &boot().rom_runs[..boot().rom_run_count as usize];
    let mut sector = (offset / SECTOR) as u32;
    let mut done = 0;
    while done < len {
        let count = together(runs, sector, ((len - done) / SECTOR) as u32);
        let at = locate(runs, sector).unwrap_or(0);
        if !(0..5).any(|_| other::read_card(at, count, to + done)) {
            crash::stop("The card does not answer.", &Regs::default());
        }
        sector += count;
        done += count as usize * SECTOR;
    }
    forget(to, len);
}
