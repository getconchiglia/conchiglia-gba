//! The timers of the GBA, on those of the DS.
//!
//! The clock of the DS is twice as fast, and it can be divided by the same numbers. A timer
//! therefore has to count twice as far. Where that does not fit in 16 bits, it goes slower.

/// The clock of a timer is divided by 1, 64, 256 or 1024: these are the logarithms.
const DIVIDERS: [u32; 4] = [0, 6, 8, 10];
const FULL: u32 = 0x1_0000;

/// Bits of the control register, the same on both.
pub const CASCADE: u16 = 4;
pub const INTERRUPT: u16 = 0x40;
pub const ON: u16 = 0x80;

/// How a timer of the DS does the work of one of the GBA.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// Where it starts to count.
    pub start: u16,
    /// The divider, as the register has it.
    pub divider: u16,
    /// How often to double what it counts, or to halve it if this is negative.
    shift: i32,
    /// Where that of the GBA starts.
    gba_start: u16,
}

impl Plan {
    pub const NONE: Self = Self {
        start: 0,
        divider: 0,
        shift: 0,
        gba_start: 0,
    };

    pub fn new(gba_start: u16, control: u16) -> Self {
        if control & CASCADE != 0 {
            // It counts how often the one before has finished, whatever the clock.
            return Self {
                start: gba_start,
                divider: 0,
                shift: 0,
                gba_start,
            };
        }
        let divided = DIVIDERS[usize::from(control & 3)];
        let ticks = FULL - u32::from(gba_start);
        // Twice the ticks of the GBA, in ticks of each divider.
        let fits = |by: &u32| {
            divided + 1 >= *by && ticks << (divided + 1 - by) <= FULL
                || divided + 1 < *by && ticks >> (by - divided - 1) <= FULL
        };
        let choice = DIVIDERS.iter().position(fits).unwrap_or(3);
        let shift = DIVIDERS[choice] as i32 - divided as i32 - 1;
        let count = if shift < 0 {
            ticks << -shift
        } else {
            // To the nearest.
            ((ticks + (1 << shift >> 1)) >> shift).max(1)
        };
        Self {
            start: (FULL - count.min(FULL)) as u16,
            divider: choice as u16,
            shift,
            gba_start,
        }
    }

    /// What the timer of the GBA would say when that of the DS says this.
    pub fn read(&self, count: u16) -> u16 {
        let passed = u32::from(count.wrapping_sub(self.start));
        let passed = if self.shift < 0 {
            passed >> -self.shift
        } else {
            passed << self.shift
        };
        self.gba_start.wrapping_add(passed as u16)
    }
}

/// How many cycles of the GBA pass between two samples of a sound, if this timer gives the pace.
pub fn period(gba_start: u16, control: u16) -> u32 {
    (FULL - u32::from(gba_start)) << DIVIDERS[usize::from(control & 3)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lasts_as_long() {
        for control in 0..4 {
            for ticks in [1, 2, 16, 1254, 32767, 32768, 32769, 50000, 65535, 65536] {
                let start = (FULL - ticks) as u16;
                let plan = Plan::new(start, control);
                let divided = |by: u16| 1_u64 << DIVIDERS[usize::from(by)];
                let wanted = u64::from(ticks) * divided(control) * 2;
                let lasts = u64::from(FULL - u32::from(plan.start)) * divided(plan.divider);
                if control == 3 && ticks > 32768 {
                    // More than two seconds, which no timer of the DS can do.
                    assert_eq!(lasts, 65536 * 1024);
                    continue;
                }
                let off = wanted.abs_diff(lasts);
                assert!(off * 500 <= wanted, "{control} {ticks}: {off}");
                if ticks <= 32768 {
                    assert_eq!(off, 0);
                }
                assert_eq!(plan.read(plan.start), start);
                assert!(plan.read(u16::MAX) >= start);
            }
        }
    }

    #[test]
    fn counts_what_the_game_expects() {
        let plan = Plan::new(0, 0);
        assert_eq!((plan.start, plan.divider), (0xF800, 1));
        assert_eq!(plan.read(plan.start + 100), 3200);
        let plan = Plan::new(0xFF00, 1);
        assert_eq!((plan.start, plan.divider), (0x8000, 0));
        assert_eq!(plan.read(0x8000 + 8 * 128), 0xFF08);
        let plan = Plan::new(0x1234, CASCADE | 3);
        assert_eq!((plan.start, plan.divider), (0x1234, 0));
        assert_eq!(plan.read(0x2000), 0x2000);
        assert_eq!(period((FULL - 1254) as u16, 0), 1254);
        assert_eq!(period(0xFFFF, 1), 64);
    }
}
