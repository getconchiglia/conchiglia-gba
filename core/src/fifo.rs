//! The pace of recorded sounds.
//!
//! On the GBA, a timer takes samples from a queue, which is refilled from memory. Here the
//! samples go to a ring, from which the DS plays them by itself. Nothing tells how far it has
//! got, but both sides follow the same clock, so that can be calculated, without ever being
//! wrong by more than a sample.
//!
//! A frame of the DS is a little shorter than one of the GBA, and games count on a fixed number
//! of samples in each. So the sound is played faster by the same amount, a third of a percent.

use crate::ipc::RING;
use crate::lcd::{DS_FRAME, DS_LINE, DS_LINES, FRAME};

/// How many samples wait in the ring. More are safer, but are heard later.
const LEAD: i32 = 96;
/// Below this, the DS could not keep up, and no game goes there.
const SHORTEST: u32 = 128;

#[derive(Clone, Copy, Debug, Default)]
pub struct Pace {
    /// Cycles of the GBA for each sample.
    period: u32,
    /// Ticks of the DS for each sample, now.
    ticks: u32,
    /// What is left of the last sample taken, and of the last one played.
    taken: u32,
    played: u32,
    /// How many samples there are between the two.
    lead: i32,
    /// Where the next one goes.
    pub place: u32,
}

impl Pace {
    pub const NONE: Self = Self {
        period: 0,
        ticks: 0,
        taken: 0,
        played: 0,
        lead: 0,
        place: 0,
    };

    /// The ring starts with silence, as long as the lead.
    pub fn start(period: u32) -> Self {
        let mut pace = Self {
            lead: LEAD,
            place: LEAD as u32,
            ..Self::default()
        };
        pace.set(period);
        pace
    }

    /// The game changes the speed.
    pub fn set(&mut self, period: u32) {
        if period != self.period {
            self.period = period.clamp(SHORTEST, 0xFFFF);
            (self.taken, self.played) = (0, 0);
            self.choose();
        }
    }

    pub fn is_at(&self, period: u32) -> bool {
        self.period == period.clamp(SHORTEST, 0xFFFF)
    }

    /// The number of ticks for each sample, to be passed to the ARM7 when it changes.
    pub fn ticks(&self) -> u32 {
        self.ticks
    }

    /// So many lines have passed. Returns how many samples to take from the game.
    pub fn pass(&mut self, lines: u32) -> u32 {
        // What a frame of the DS has less is spread over all its lines.
        self.taken += lines * FRAME;
        let each = self.period * DS_LINES;
        let take = self.taken / each;
        self.taken -= take * each;

        self.played += lines * DS_LINE;
        let play = self.played / self.ticks;
        self.played -= play * self.ticks;

        self.lead += take as i32 - play as i32;
        self.choose();
        take
    }

    /// The right number of ticks is between two whole ones.
    fn choose(&mut self) {
        let less = (u64::from(self.period) * u64::from(DS_FRAME) / u64::from(FRAME)) as u32;
        self.ticks = less + u32::from(self.lead < LEAD);
    }

    /// The place of the next sample.
    #[expect(clippy::should_implement_trait, reason = "it never ends")]
    pub fn next(&mut self) -> usize {
        let place = self.place as usize;
        self.place = (self.place + 1) & (RING as u32 - 1);
        place
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neither_side_gets_away() {
        // The speeds of the usual sound library, and some others.
        for period in [
            2925, 2132, 1597, 1254, 1066, 798, 627, 532, 457, 418, 399, 512, 65535, 1,
        ] {
            let mut pace = Pace::start(period);
            assert!(pace.is_at(period));
            let real = pace.period;
            let mut taken = 0_u64;
            for tick in 1..=200_000_u64 {
                taken += u64::from(pace.pass(8));
                assert!((LEAD - 24..LEAD + 24).contains(&pace.lead), "{period}");
                let frames = tick * 8 * u64::from(FRAME) / u64::from(DS_LINES);
                assert!(taken.abs_diff(frames / u64::from(real)) <= 1);
            }
        }
    }

    #[test]
    fn a_frame_has_the_samples_that_games_expect() {
        let mut pace = Pace::start(1254);
        for _ in 0..1000 {
            let lines = [8; 32].into_iter().chain([7]);
            assert_eq!(lines.map(|lines| pace.pass(lines)).sum::<u32>(), 224);
        }
    }

    #[test]
    fn goes_around_the_ring() {
        let mut pace = Pace::start(1000);
        let places: Vec<_> = (0..RING).map(|_| pace.next()).collect();
        assert_eq!((places[0], pace.next()), (LEAD as usize, LEAD as usize));
        assert_eq!(places[RING - 1], LEAD as usize - 1);
    }
}
