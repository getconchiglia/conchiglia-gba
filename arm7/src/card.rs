//! Reads pieces of the game from the card, and keeps the save on it up to date.

use crate::{ffi, shared, tell};
use core::ptr::{addr_of, addr_of_mut, read_volatile, write_volatile};
#[cfg(feature = "measure")]
use gba_core::ipc::{REPORT, REPORT_LEN};
use gba_core::ipc::{Run, SAVE, SECTOR, locate};

/// After the last change, the save is written when this many frames have passed. Games write it
/// in many small steps.
const QUIET: u32 = 20;
/// While the game keeps changing it, this is how long it may take.
const LONGEST: u32 = 300;

pub struct Card {
    device: u32,
    save_len: u32,
    served: u32,
    /// Frames since something changed first, and since there is nothing new.
    waited: u32,
    quiet: u32,
    changes: u32,
    /// The last report that was seen, and which of its sectors comes next.
    #[cfg(feature = "measure")]
    report: (u32, usize),
}

impl Card {
    pub fn new() -> Self {
        // SAFETY: the loader has filled this in before the game starts.
        let (device, save_len) = unsafe {
            let boot = addr_of!((*shared()).boot);
            (
                read_volatile(addr_of!((*boot).device)),
                read_volatile(addr_of!((*boot).save_len)),
            )
        };
        Self {
            device,
            save_len,
            served: 0,
            waited: 0,
            quiet: 0,
            changes: 0,
            #[cfg(feature = "measure")]
            report: (0, REPORT_LEN / SECTOR),
        }
    }

    /// To be called for each frame, too. Returns whether there is more to write.
    #[cfg(feature = "measure")]
    pub fn keep_report(&mut self) -> bool {
        // SAFETY: the ARM9 counts a report when all of it is in memory. The runs were filled in
        // by the loader, and belong to a file that is only for this.
        unsafe {
            let report = read_volatile(addr_of!((*shared()).from9.report));
            if report != self.report.0 {
                self.report = (report, 0);
            }
            let sector = self.report.1;
            if sector * SECTOR >= REPORT_LEN {
                return false;
            }
            let boot = addr_of!((*shared()).boot);
            let count = read_volatile(addr_of!((*boot).report_run_count)) as usize;
            let first = addr_of!((*boot).report_runs).cast::<Run>();
            let runs = core::slice::from_raw_parts(first, count);
            if let Some(at) = locate(runs, sector as u32) {
                let from = (REPORT + sector * SECTOR) as *const _;
                ffi::blkDevWriteSectors(self.device, from, at, 1);
            }
            self.report.1 += 1;
            true
        }
    }

    /// Reads what the ARM9 waits for.
    pub fn serve(&mut self) {
        // SAFETY: the ARM9 fills in the request before it counts it, and waits for the answer.
        unsafe {
            let from9 = addr_of!((*shared()).from9);
            let asked = read_volatile(addr_of!((*from9).disk_asked));
            if asked == self.served {
                return;
            }
            let is_read = ffi::blkDevReadSectors(
                self.device,
                read_volatile(addr_of!((*from9).disk_into)) as *mut _,
                read_volatile(addr_of!((*from9).disk_sector)),
                read_volatile(addr_of!((*from9).disk_count)),
            );
            self.served = asked;
            tell(|to| addr_of_mut!((*to).disk_failed), u32::from(!is_read));
            tell(|to| addr_of_mut!((*to).disk_served), asked);
        }
    }

    fn changed(&self) -> impl Iterator<Item = usize> + use<> {
        let count = self.save_len as usize / SECTOR;
        // SAFETY: the ARM9 only sets these, and only this processor clears them.
        (0..count)
            .filter(|i| unsafe { read_volatile(addr_of!((*shared()).from9.changed[*i])) } != 0)
    }

    /// To be called for each frame.
    pub fn keep_save(&mut self) {
        let changes = self.changed().count() as u32;
        if changes == 0 {
            (self.waited, self.quiet, self.changes) = (0, 0, 0);
            return;
        }
        self.waited += 1;
        self.quiet += 1;
        if changes != self.changes {
            self.changes = changes;
            self.quiet = 0;
        }
        if self.quiet >= QUIET || self.waited >= LONGEST {
            self.write_next();
        }
    }

    /// Writes one part at a time, so that a game that waits for the card does not wait long.
    fn write_next(&mut self) -> bool {
        let Some(sector) = self.changed().next() else {
            return false;
        };
        // SAFETY: clears the mark first. What the game changes from here on marks it again. The
        // runs were filled in by the loader.
        let is_written = unsafe {
            write_volatile(addr_of_mut!((*shared()).from9.changed[sector]), 0);
            let boot = addr_of!((*shared()).boot);
            let count = read_volatile(addr_of!((*boot).save_run_count)) as usize;
            let first = addr_of!((*boot).save_runs).cast::<Run>();
            let runs = core::slice::from_raw_parts(first, count);
            locate(runs, sector as u32).is_some_and(|at| {
                let from = (SAVE + sector * SECTOR) as *const _;
                ffi::blkDevWriteSectors(self.device, from, at, 1)
            })
        };
        self.changes = self.changes.saturating_sub(1);
        if !is_written {
            // Tried again later.
            // SAFETY: as above.
            unsafe { write_volatile(addr_of_mut!((*shared()).from9.changed[sector]), 1) };
            self.waited = 0;
            self.quiet = 0;
        }
        tell(
            |to| unsafe { addr_of_mut!((*to).save_failed) },
            u32::from(!is_written),
        );
        is_written
    }

    /// Writes all that is left, before the console restarts.
    pub fn finish(&mut self) {
        let mut attempts = 0;
        while self.changed().next().is_some() && attempts < 3 {
            if !self.write_next() {
                attempts += 1;
            }
        }
    }
}
