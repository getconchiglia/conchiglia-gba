//! What the two processors and the loader tell each other.
//!
//! All of it is in main memory, at an address that is the same with 4 and with 16 MB: with 4,
//! the memory repeats. The ARM9 has a cache and the ARM7 does not, so nothing that one writes
//! shares a line of 32 bytes with what the other does.

/// The program that takes the place of the loader.
pub const HYPERVISOR: usize = 0x02F4_0000;
/// [`Shared`].
pub const SHARED: usize = 0x02F7_8000;
/// The save, as it is in the file.
pub const SAVE: usize = 0x02F8_0000;
/// No game has more.
pub const SAVE_MAX: usize = 128 * 1024;
/// From here on, pieces of the game.
pub const SPARE: usize = SAVE + SAVE_MAX;
/// Here begins what belongs to the system on the ARM7.
pub const SPARE_END: usize = 0x02FC_C000;

/// The work memory of the GBA is where it has always been.
pub const EWRAM: usize = 0x0200_0000;
pub const EWRAM_LEN: usize = 256 * 1024;
/// The beginning of the game follows it.
pub const ROM: usize = EWRAM + EWRAM_LEN;
/// How much of a game fits between the two, with 4 and with 16 MB.
pub const ROM_ROOM_DS: usize = 0x0034_0000 - EWRAM_LEN;
pub const ROM_ROOM_DSI: usize = HYPERVISOR - ROM;
/// When a game is longer than that, less of it stays in memory, so that the pieces of the rest
/// have more room, and the code among them: see [`crate::far`].
pub const ROM_KEEP_DS: usize = 2 * 1024 * 1024;
pub const ROM_KEEP_DSI: usize = 12 * 1024 * 1024;

/// The rest of a game is read in pieces as long as this.
pub const PIECE: usize = 8 * 1024;
pub const SECTOR: usize = 512;

/// How the sectors of a file follow each other on the card.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Run {
    /// The first sector of the file that is here.
    pub from: u32,
    /// Where it is on the card.
    pub at: u32,
}

/// The sector of the card with this one of the file. The runs are in order, from sector 0.
pub fn locate(runs: &[Run], sector: u32) -> Option<u32> {
    let after = runs.partition_point(|run| run.from <= sector);
    let run = runs.get(after.checked_sub(1)?)?;
    Some(run.at + (sector - run.from))
}

/// How many sectors from this one on are next to each other, `max` at most.
pub fn together(runs: &[Run], sector: u32, max: u32) -> u32 {
    let after = runs.partition_point(|run| run.from <= sector);
    runs.get(after)
        .map_or(max, |next| max.min(next.from - sector))
}

pub const ROM_RUNS: usize = 1024;
pub const SAVE_RUNS: usize = 64;
pub const REPORT_RUNS: usize = 16;
/// How many samples wait to be heard. A power of two.
pub const RING: usize = 1024;
/// How many orders for the sound may wait. A power of two.
pub const ORDERS: usize = 256;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum Screen {
    #[default]
    Top = 0,
    Bottom = 1,
}

/// In [`From7::keys`]: the game is on the lower screen.
pub const BELOW: u32 = 1 << 16;

/// For [`Boot::lighter`].
pub const LIGHTER_MAX: u32 = 3;

/// Written by the loader before the game starts.
#[repr(C, align(32))]
pub struct Boot {
    /// How long the game is, and how much of it is in memory from [`ROM`] on.
    pub rom_len: u32,
    pub rom_here: u32,
    /// Which card reader it comes from, as the system numbers them.
    pub device: u32,
    /// [`crate::save::Kind`], and the length of the file.
    pub save_kind: u32,
    pub save_len: u32,
    /// [`Screen`], until the buttons choose another.
    pub screen: u32,
    /// Whether the picture keeps its size instead of filling the screen.
    pub is_small: u32,
    /// How much lighter the picture is, up to [`LIGHTER_MAX`].
    pub lighter: u32,
    /// Whether the cartridge has a clock.
    pub has_clock: u32,
    pub is_dsi: u32,
    pub rom_run_count: u32,
    pub save_run_count: u32,
    /// Whether there is a program to go back to: see [`crate::autoload`].
    pub has_quit: u32,
    pub report_run_count: u32,
    pub report_runs: [Run; REPORT_RUNS],
    pub save_runs: [Run; SAVE_RUNS],
    pub rom_runs: [Run; ROM_RUNS],
    pub quit: [u8; crate::autoload::LEN],
}

/// Written by the ARM9.
#[repr(C, align(32))]
pub struct From9 {
    /// How many orders there have been.
    pub ordered: u32,
    /// Changes to ask for a piece of the card.
    pub disk_asked: u32,
    pub disk_sector: u32,
    pub disk_count: u32,
    pub disk_into: u32,
    /// Asks to leave.
    pub leave: u32,
    pub orders: [u32; ORDERS],
    /// Which parts of the save have changed. The ARM7 clears them before it writes them.
    pub changed: [u8; SAVE_MAX / SECTOR],
    pub rings: [[i8; RING]; 2],
    /// The third voice, and the short noise.
    pub wave: [i8; 64],
    pub metal: [i8; crate::psg::METAL],
    /// How many reports there have been: see [`REPORT`].
    pub report: u32,
}

/// Whether all these buttons are held. Both registers have zeros for them.
pub const fn are_held(keys: u32, buttons: u32) -> bool {
    keys & buttons == 0
}

/// Buttons that the GBA has too, as in the register that both processors see.
pub const LEFT: u32 = 1 << 5;
pub const UP: u32 = 1 << 6;
pub const DOWN: u32 = 1 << 7;
/// Those that only the ARM7 sees, as in [`From7::keys`].
pub const X: u32 = 1;
pub const Y: u32 = 1 << 1;

/// What the game sees of the buttons: not those that change the picture while X or Y is held.
pub const fn keys_for_game(keys: u16, others: u32) -> u16 {
    let mut hidden = 0;
    if are_held(others, X) {
        hidden |= UP | DOWN;
    }
    if are_held(others, Y) {
        hidden |= LEFT;
    }
    keys | hidden as u16
}

/// Whether the game is on the lower screen, given where it was and what is held: X and down bring
/// it there, X and up to the upper one.
pub const fn is_below(was_below: bool, keys: u16, others: u32) -> bool {
    let keys = keys as u32;
    match (are_held(keys, UP), are_held(keys, DOWN)) {
        (true, false) if are_held(others, X) => false,
        (false, true) if are_held(others, X) => true,
        _ => was_below,
    }
}

/// Written by the ARM7.
#[repr(C, align(32))]
pub struct From7 {
    /// The last request that was served, and whether it went well.
    pub disk_served: u32,
    pub disk_failed: u32,
    /// X, Y and the lid, as in the register of the ARM7, and [`BELOW`].
    pub keys: u32,
    /// Year, month, day, day of the week, hour, minute and second, as the clock writes them.
    pub clock: [u8; 8],
    pub is_ready: u32,
    pub save_failed: u32,
}

#[repr(C)]
pub struct Shared {
    pub boot: Boot,
    pub from9: From9,
    pub from7: From7,
}

const _: () = assert!(SHARED + size_of::<Shared>() <= SAVE);

/// The orders for the sound: a register and what to write there, or one of these with the
/// number of a channel.
pub mod order {
    pub const fn register(at: u32, value: u16) -> u32 {
        at << 16 | value as u32
    }
    /// The samples of a channel begin, at this many ticks each.
    pub const START: u32 = 0x100;
    pub const STOP: u32 = 0x102;
    /// Only the ticks change.
    pub const PACE: u32 = 0x104;
    /// For the tests: everything that is heard on the left goes to [`super::RECORDING`].
    pub const RECORD: u32 = 0x106;
}

/// Only for the tests, as samples of 16 bits.
pub const RECORDING: usize = 0x02F7_C000;
pub const RECORDING_LEN: usize = 4096;
const _: () = assert!(SHARED + size_of::<Shared>() <= RECORDING);
const _: () = assert!(RECORDING + RECORDING_LEN * 2 <= REPORT);

/// Where the time goes, as text. Only with the feature `measure`.
pub const REPORT: usize = 0x02F7_E000;
pub const REPORT_LEN: usize = 8 * 1024;
const _: () = assert!(REPORT + REPORT_LEN <= SAVE);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_sectors() {
        let runs = [(0, 100), (8, 300), (24, 108)].map(|(from, at)| Run { from, at });
        for (sector, at) in [
            (0, 100),
            (7, 107),
            (8, 300),
            (23, 315),
            (24, 108),
            (99, 183),
        ] {
            assert_eq!(locate(&runs, sector), Some(at));
        }
        assert_eq!(locate(&[], 0), None);
        assert_eq!(together(&runs, 0, 16), 8);
        assert_eq!(together(&runs, 5, 2), 2);
        assert_eq!(together(&runs, 9, 16), 15);
        assert_eq!(together(&runs, 30, 16), 16);
    }

    #[test]
    fn buttons_for_the_picture_are_hidden() {
        let keys = |held: u32| 0x3FF & !held as u16;
        let all = keys(LEFT | UP | DOWN | 1);
        assert_eq!(keys_for_game(all, 0x7F), all);
        assert_eq!(keys_for_game(all, 0x7F & !X), keys(LEFT | 1));
        assert_eq!(keys_for_game(all, 0x7F & !Y), keys(UP | DOWN | 1));
        assert_eq!(keys_for_game(all, 0x7F & !X & !Y), keys(1));
        assert!(are_held(0x7C, X | Y) && !are_held(0x7D, X | Y));
    }

    #[test]
    fn buttons_choose_the_screen() {
        let keys = |held: u32| 0x3FF & !held as u16;
        let with_x = 0x7F & !X;
        for was in [false, true] {
            assert!(is_below(was, keys(DOWN), with_x));
            assert!(!is_below(was, keys(UP), with_x));
            // Anything else leaves it where it is.
            for (held, others) in [
                (DOWN, 0x7F),
                (UP, 0x7F & !Y),
                (0, with_x),
                (UP | DOWN, with_x),
            ] {
                assert_eq!(is_below(was, keys(held), others), was);
            }
        }
    }

    #[test]
    fn nobody_shares_a_line() {
        for at in [
            core::mem::offset_of!(Shared, boot),
            core::mem::offset_of!(Shared, from9),
            core::mem::offset_of!(Shared, from7),
        ] {
            assert_eq!(at % 32, 0);
        }
        assert_eq!(size_of::<Boot>() % 32 + size_of::<From9>() % 32, 0);
        assert_eq!((HYPERVISOR | SHARED | SAVE | SPARE) % PIECE, 0);
        // The same place with 4 MB.
        assert_eq!(ROM_ROOM_DS, (HYPERVISOR & 0x3F_FFFF) - EWRAM_LEN);
    }
}
