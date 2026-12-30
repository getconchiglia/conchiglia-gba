//! The clock that a few cartridges have.
//!
//! It is connected to four pins that the game reads and writes at three addresses of the
//! cartridge. The bits go one by one, at the pace of the first pin.

/// Where the pins are, from the beginning of the cartridge.
pub const DATA: u32 = 0xC4;
pub const DIRECTION: u32 = 0xC6;
pub const CONTROL: u32 = 0xC8;

const PACE: u16 = 1;
const BIT: u16 = 2;
const SELECT: u16 = 4;

/// The time is written as on a display: 0x59 is 59.
pub type Time = [u8; 7];
/// The hours go to 24.
const STATUS: u8 = 0x40;

#[derive(Default)]
pub struct Clock {
    pins: u16,
    direction: u16,
    can_read: bool,
    /// How many bits have come since the clock was selected.
    count: u32,
    command: u8,
    answer: Time,
}

impl Clock {
    pub const fn new() -> Self {
        Self {
            pins: 0,
            direction: 0,
            can_read: false,
            count: 0,
            command: 0,
            answer: [0; 7],
        }
    }

    /// `None` if the game cannot see the pins, and finds what is in the cartridge.
    pub fn read(&self, at: u32) -> Option<u16> {
        self.can_read.then_some(match at {
            DATA => self.pins,
            DIRECTION => self.direction,
            _ => 1,
        })
    }

    /// `now` is only asked when the game wants to know the time.
    pub fn write(&mut self, at: u32, value: u16, now: impl FnOnce() -> Time) {
        match at {
            DATA => self.set(value, now),
            DIRECTION => self.direction = value & 15,
            _ => self.can_read = value & 1 != 0,
        }
    }

    fn set(&mut self, value: u16, now: impl FnOnce() -> Time) {
        let before = self.pins;
        // The pins that the game reads keep what the clock says.
        self.pins = value & self.direction | before & !self.direction;
        if before & self.pins & SELECT == 0 {
            // Being selected is not yet a bit.
            self.count = 0;
            return;
        }
        if before & PACE != 0 || self.pins & PACE == 0 {
            return;
        }
        let bit = self.pins >> 1 & 1;
        if self.count < 8 {
            // The command comes from the highest bit on, the rest from the lowest.
            self.command = self.command << 1 | bit as u8;
            if self.count == 7 {
                let time = now();
                self.answer = match self.command >> 1 & 7 {
                    1 => [STATUS, 0, 0, 0, 0, 0, 0],
                    2 => time,
                    3 => [time[4], time[5], time[6], 0, 0, 0, 0],
                    _ => [0; 7],
                };
            }
        } else if self.command & 1 != 0 && self.direction & BIT == 0 {
            let at = self.count as usize - 8;
            let byte = self.answer.get(at / 8).copied().unwrap_or(0xFF);
            let bit = u16::from(byte >> (at % 8) & 1);
            self.pins = self.pins & !BIT | bit << 1;
        }
        self.count += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: Time = [0x26, 0x12, 0x28, 0x01, 0x17, 0x45, 0x59];

    /// Speaks to it as games do.
    fn ask(clock: &mut Clock, command: u8, len: usize) -> Vec<u8> {
        let mut set = |at, value| clock.write(at, value, || NOW);
        set(DATA, PACE);
        set(DIRECTION, 7);
        set(DATA, PACE | SELECT);
        for i in (0..8).rev() {
            let bit = u16::from(command >> i & 1) << 1;
            set(DATA, SELECT | bit);
            set(DATA, SELECT | bit | PACE);
        }
        set(DIRECTION, 5);
        let mut bytes = Vec::new();
        for _ in 0..len {
            let mut byte = 0;
            for _ in 0..8 {
                clock.write(DATA, SELECT, || NOW);
                clock.write(DATA, SELECT | PACE, || NOW);
                byte = byte >> 1 | (clock.read(DATA).unwrap() >> 1 & 1) << 7;
            }
            bytes.push(byte as u8);
        }
        clock.write(DATA, PACE, || NOW);
        bytes
    }

    #[test]
    fn tells_the_time() {
        let mut clock = Clock::default();
        assert_eq!(clock.read(DATA), None);
        clock.write(CONTROL, 1, || NOW);
        assert_eq!(clock.read(CONTROL), Some(1));
        assert_eq!(ask(&mut clock, 0x63, 1), [0x40]);
        assert_eq!(ask(&mut clock, 0x65, 7), NOW);
        assert_eq!(ask(&mut clock, 0x67, 3), NOW[4..]);
        // A reset, and once more.
        assert!(ask(&mut clock, 0x60, 0).is_empty());
        assert_eq!(ask(&mut clock, 0x65, 7), NOW);
        clock.write(CONTROL, 0, || NOW);
        assert_eq!(clock.read(DATA), None);
    }
}
