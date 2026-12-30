//! The card reader of the console, or the flashcard.

use crate::ffi;
use core::ptr::addr_of_mut;
use gba_core::fat::{Disk, Error, Result};
use gba_core::ipc::{Run, SECTOR, locate, together};

/// As the system library numbers them.
const FLASHCARD: u32 = 0;
const SD: u32 = 1;

pub struct Card {
    pub device: u32,
}

impl Card {
    pub fn open() -> Option<Self> {
        // SAFETY: the ARM7 answers from now on.
        let has = |device| unsafe { ffi::blkDevIsPresent(device) && ffi::blkDevInit(device) };
        let devices: &[u32] = if ffi::is_dsi() {
            &[SD, FLASHCARD]
        } else {
            &[FLASHCARD]
        };
        let device = *devices.iter().find(|device| has(**device))?;
        Some(Self { device })
    }

    /// Reads whole sectors of a file, from `at` on.
    pub fn read_file(&mut self, runs: &[Run], at: u32, into: &mut [u8]) -> Result<()> {
        let mut sector = at / SECTOR as u32;
        let mut rest = into;
        while !rest.is_empty() {
            let count = together(runs, sector, (rest.len() / SECTOR) as u32);
            let (piece, after) = rest.split_at_mut(count as usize * SECTOR);
            let on_card = locate(runs, sector).ok_or(Error::Damaged)?;
            self.read(on_card, piece)?;
            (sector, rest) = (sector + count, after);
        }
        Ok(())
    }
}

/// The ARM7 only reaches the main memory, and the cache works with lines of 32 bytes.
#[repr(align(32))]
struct Buffer([u8; SECTOR]);

static mut BUFFER: Buffer = Buffer([0; SECTOR]);

fn buffer() -> &'static mut [u8; SECTOR] {
    // SAFETY: only used in the two functions below, one at a time.
    unsafe { &mut (*addr_of_mut!(BUFFER)).0 }
}

fn can_go_straight(bytes: &[u8]) -> bool {
    let at = bytes.as_ptr() as usize;
    at.is_multiple_of(32) && (0x0200_0000..0x02FF_0000).contains(&at)
}

fn check(is_done: bool) -> Result<()> {
    if is_done { Ok(()) } else { Err(Error::Card) }
}

impl Disk for Card {
    fn read(&mut self, sector: u32, into: &mut [u8]) -> Result<()> {
        let read = |sector, into: &mut [u8]| {
            let count = (into.len() / SECTOR) as u32;
            // SAFETY: the slice has room for that many.
            check(unsafe {
                ffi::blkDevReadSectors(self.device, into.as_mut_ptr().cast(), sector, count)
            })
        };
        if can_go_straight(into) {
            return read(sector, into);
        }
        for (sector, piece) in (sector..).zip(into.as_chunks_mut::<SECTOR>().0) {
            read(sector, buffer())?;
            piece.copy_from_slice(buffer());
        }
        Ok(())
    }

    fn write(&mut self, sector: u32, from: &[u8]) -> Result<()> {
        for (sector, piece) in (sector..).zip(from.as_chunks::<SECTOR>().0) {
            buffer().copy_from_slice(piece);
            // SAFETY: the buffer is one sector.
            check(unsafe {
                ffi::blkDevWriteSectors(self.device, buffer().as_ptr().cast(), sector, 1)
            })?;
        }
        Ok(())
    }
}
