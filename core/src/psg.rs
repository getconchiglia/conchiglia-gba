//! The four voices that the GBA makes by itself, for the sound hardware of the DS.
//!
//! The DS can make the same waves, but has nothing that lets them fade, slide or end. That
//! happens here, 256 times each second.

/// What the hardware of the DS has to do for a voice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Voice {
    pub is_on: bool,
    /// Up to 127, on each side.
    pub left: u8,
    pub right: u8,
    /// Ticks for each step of the wave.
    pub ticks: u32,
    /// The form of the wave, for the first two.
    pub duty: u8,
    /// Changes when the wave has to start again.
    pub started: u8,
}

/// The registers, from the beginning of those for the sound.
mod at {
    pub const SWEEP: usize = 0x00;
    pub const WAVE: usize = 0x10;
    pub const VOLUME: usize = 0x20;
    pub const RATIO: usize = 0x22;
    pub const POWER: usize = 0x24;
    pub const PATTERN: usize = 0x30;
}
/// The first register for the sound.
pub const FIRST: u32 = 0x60;
/// Where each voice has its length and volume, and its speed.
const SHAPE: [usize; 4] = [0x02, 0x08, 0x12, 0x18];
const SPEED: [usize; 4] = [0x04, 0x0C, 0x14, 0x1C];

const START: u16 = 1 << 15;
const HAS_END: u16 = 1 << 14;

#[derive(Clone, Copy, Default)]
struct State {
    is_on: bool,
    /// In steps of 1/256 of a second.
    left: u32,
    volume: u8,
    fade: u32,
    started: u8,
}

pub struct Psg {
    registers: [u16; 0x20],
    /// The two banks of the wave that games write.
    pattern: [[u16; 8]; 2],
    states: [State; 4],
    /// The speed of the first voice, which slides.
    slide: u32,
    slide_left: u32,
    step: u32,
    /// Changes when the wave does.
    pub pattern_changes: u32,
}

impl Default for Psg {
    fn default() -> Self {
        Self::new()
    }
}

impl Psg {
    pub const fn new() -> Self {
        let state = State {
            is_on: false,
            left: 0,
            volume: 0,
            fade: 0,
            started: 0,
        };
        Self {
            registers: [0; 0x20],
            pattern: [[0; 8]; 2],
            states: [state; 4],
            slide: 0,
            slide_left: 0,
            step: 0,
            pattern_changes: 0,
        }
    }

    fn get(&self, at: usize) -> u16 {
        self.registers[at / 2]
    }

    /// `at` counts from [`FIRST`].
    pub fn write(&mut self, at: u32, value: u16) {
        let at = at as usize & !1;
        if (at::PATTERN..at::PATTERN + 0x10).contains(&at) {
            // Games write to the bank that is not played.
            let bank = usize::from(self.get(at::WAVE) >> 6 & 1 ^ 1);
            self.pattern[bank][(at - at::PATTERN) / 2] = value;
            self.pattern_changes += 1;
            return;
        }
        if at >= self.registers.len() * 2 {
            return;
        }
        if at == at::POWER && value & 0x80 == 0 {
            // Everything goes silent and is forgotten.
            self.registers[..at::POWER / 2].fill(0);
            for state in &mut self.states {
                state.is_on = false;
            }
        }
        let before = core::mem::replace(&mut self.registers[at / 2], value);
        if at == at::WAVE && (before ^ value) & 0x60 != 0 {
            self.pattern_changes += 1;
        }
        for voice in 0..4 {
            if at == SHAPE[voice] {
                self.states[voice].left = self.length(voice);
            }
            if at == SPEED[voice] && value & START != 0 {
                self.start(voice);
            }
        }
    }

    fn length(&self, voice: usize) -> u32 {
        let shape = u32::from(self.get(SHAPE[voice]));
        if voice == 2 {
            256 - (shape & 0xFF)
        } else {
            64 - (shape & 63)
        }
    }

    fn start(&mut self, voice: usize) {
        let shape = self.get(SHAPE[voice]);
        let length = self.length(voice);
        let state = &mut self.states[voice];
        if state.left == 0 {
            state.left = length;
        }
        state.volume = (shape >> 12) as u8;
        state.fade = u32::from(shape >> 8 & 7);
        state.started = state.started.wrapping_add(1);
        // Without any volume, and none to come, a voice does not start.
        state.is_on = voice == 2 || shape & 0xF800 != 0;
        if voice == 0 {
            self.slide = u32::from(self.get(SPEED[0])) & 0x7FF;
            self.slide_left = u32::from(self.get(at::SWEEP) >> 4 & 7);
        }
    }

    /// To be called 256 times each second.
    pub fn tick(&mut self) {
        self.step = self.step.wrapping_add(1);
        for voice in 0..4 {
            let has_end = self.get(SPEED[voice]) & HAS_END != 0;
            let state = &mut self.states[voice];
            if has_end && state.is_on {
                state.left = state.left.saturating_sub(1);
                state.is_on = state.left > 0;
            }
        }
        if self.step.is_multiple_of(2) {
            self.sweep();
        }
        if self.step.is_multiple_of(4) {
            self.fade();
        }
    }

    fn sweep(&mut self) {
        let sweep = self.get(at::SWEEP);
        let every = u32::from(sweep >> 4 & 7);
        if every == 0 || !self.states[0].is_on {
            return;
        }
        self.slide_left = self.slide_left.saturating_sub(1);
        if self.slide_left > 0 {
            return;
        }
        self.slide_left = every;
        let shift = sweep & 7;
        if shift == 0 {
            return;
        }
        let change = self.slide >> shift;
        if sweep & 8 != 0 {
            self.slide -= change;
        } else if self.slide + change > 0x7FF {
            self.states[0].is_on = false;
        } else {
            self.slide += change;
        }
        let speed = &mut self.registers[SPEED[0] / 2];
        *speed = *speed & !0x7FF | self.slide as u16;
    }

    fn fade(&mut self) {
        for voice in [0, 1, 3] {
            let shape = self.get(SHAPE[voice]);
            let every = u32::from(shape >> 8 & 7);
            let state = &mut self.states[voice];
            if every == 0 || !state.is_on {
                continue;
            }
            state.fade = state.fade.saturating_sub(1);
            if state.fade == 0 {
                state.fade = every;
                state.volume = if shape & 0x800 != 0 {
                    (state.volume + 1).min(15)
                } else {
                    state.volume.saturating_sub(1)
                };
            }
        }
    }

    pub fn voice(&self, voice: usize) -> Voice {
        let state = self.states[voice];
        let shape = self.get(SHAPE[voice]);
        let speed = u32::from(self.get(SPEED[voice]));
        let slow = 2048 - (speed & 0x7FF);
        let (volume, ticks) = match voice {
            // Eight steps for each wave.
            0 | 1 => (u32::from(state.volume), slow * 16),
            2 => {
                let volume = match shape >> 13 {
                    0 => 0,
                    1 => 15,
                    2 => 8,
                    3 => 4,
                    _ => 11,
                };
                (volume, slow * 8)
            }
            _ => {
                let (ratio, shift) = (speed & 7, speed >> 4 & 15);
                let ticks = if ratio == 0 { 16 } else { 32 * ratio };
                (state.volume.into(), ticks << (shift + 1))
            }
        };
        let sides = u32::from(self.get(at::VOLUME));
        // Of all four together, a quarter, a half or everything.
        let ratio = 2_u32.saturating_sub(u32::from(self.get(at::RATIO) & 3));
        let side = |on: u32, level: u32| {
            if sides >> (on + voice as u32) & 1 == 0 {
                return 0;
            }
            // 15 times 8 is nearly what the hardware takes.
            (((volume * ((sides >> level & 7) + 1) * 127 + 60) / 120) >> ratio) as u8
        };
        let is_playing = voice != 2 || self.get(at::WAVE) & 0x80 != 0;
        let has_power = self.get(at::POWER) & 0x80 != 0;
        Voice {
            is_on: state.is_on && is_playing && has_power,
            left: side(12, 4),
            right: side(8, 0),
            // The hardware counts up to 16 bits.
            ticks: ticks.min(0xFFFF),
            // An eighth, a quarter, a half or three quarters, in eighths less one.
            duty: [0, 1, 3, 5][usize::from(shape >> 6 & 3)],
            started: state.started,
        }
    }

    /// The samples of the third voice.
    pub fn wave(&self) -> [i8; 64] {
        let select = self.get(at::WAVE);
        let first = usize::from(select >> 6 & 1);
        let second = if select & 0x20 != 0 { first ^ 1 } else { first };
        core::array::from_fn(|i| {
            let bank = if i < 32 { first } else { second };
            let two = self.pattern[bank][i % 32 / 4].to_le_bytes();
            let byte = two[i / 2 % 2];
            // The high half of each byte comes first.
            let level = if i % 2 == 0 { byte >> 4 } else { byte & 15 };
            (level as i8 * 2 - 15) * 8
        })
    }

    /// Whether the noise is the short one, which sounds like metal.
    pub fn is_metal(&self) -> bool {
        self.get(SPEED[3]) & 8 != 0
    }

    /// Bits 0 to 3 of the register that tells which voices are heard.
    pub fn heard(&self) -> u32 {
        (0..4).fold(0, |all, i| all | u32::from(self.states[i].is_on) << i)
    }
}

/// The samples of the short noise. They repeat after 127, and the hardware takes four at a time.
pub const METAL: usize = 127 * 4;

pub fn metal() -> [i8; METAL] {
    let mut state = 0x40_u32;
    core::array::from_fn(|_| {
        let bit = state & 1;
        state >>= 1;
        if bit != 0 {
            state ^= 0x60;
        }
        if bit != 0 { 127 } else { -127 }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on() -> Psg {
        let mut psg = Psg::new();
        psg.write(0x24, 0x80);
        psg.write(0x20, 0xFF77);
        psg.write(0x22, 2);
        psg
    }

    #[test]
    fn a_square_wave() {
        let mut psg = on();
        psg.write(0x02, 0xF080);
        assert!(!psg.voice(0).is_on);
        psg.write(0x04, 0x8000 | 1750);
        let voice = psg.voice(0);
        let wanted = Voice {
            is_on: true,
            left: 127,
            right: 127,
            // 131072 / (2048 - 1750) Hz, with eight steps at 16.78 MHz.
            ticks: 298 * 16,
            duty: 3,
            started: 1,
        };
        assert_eq!(voice, wanted);
        // On one side, at half the volume.
        psg.write(0x20, 0x1073);
        assert_eq!((psg.voice(0).left, psg.voice(0).right), (127, 0));
        psg.write(0x20, 0x1130);
        assert_eq!((psg.voice(0).left, psg.voice(0).right), (64, 16));
        psg.write(0x22, 0);
        assert_eq!(psg.voice(0).left, 16);
        psg.write(0x24, 0);
        assert!(!psg.voice(0).is_on && psg.heard() == 0);
    }

    #[test]
    fn voices_end() {
        for (voice, shape, length) in [(0, 0xF000 | 60, 4), (2, 0x2000 | 250, 6), (3, 0xF03F, 1)] {
            let mut psg = on();
            psg.write(0x10, 0x80);
            psg.write(SHAPE[voice] as u32, shape);
            psg.write(SPEED[voice] as u32, START | HAS_END);
            for i in 0..length {
                assert!(psg.voice(voice).is_on, "{voice} {i}");
                psg.tick();
            }
            assert!(!psg.voice(voice).is_on, "{voice}");
            // Without an end, it goes on.
            psg.write(SPEED[voice] as u32, START);
            (0..1000).for_each(|_| psg.tick());
            assert!(psg.voice(voice).is_on);
        }
    }

    #[test]
    fn voices_fade() {
        let mut psg = on();
        // From 3 to nothing, a step every 2/64 of a second.
        psg.write(0x08, 0x3200);
        psg.write(0x0C, START);
        let volumes = [25, 17, 8, 0, 0];
        for volume in volumes {
            assert_eq!(psg.voice(1).left, volume);
            (0..8).for_each(|_| psg.tick());
        }
        psg.write(0x08, 0x0900);
        psg.write(0x0C, START);
        (0..400).for_each(|_| psg.tick());
        assert_eq!(psg.voice(1).left, 127);
    }

    #[test]
    fn the_first_voice_slides() {
        let mut psg = on();
        psg.write(0x00, 0x11);
        psg.write(0x02, 0xF000);
        psg.write(0x04, START | 1000);
        (0..2).for_each(|_| psg.tick());
        assert_eq!(psg.voice(0).ticks, (2048 - 1500) * 16);
        // The next step would be too much.
        (0..2).for_each(|_| psg.tick());
        assert!(!psg.voice(0).is_on);
        psg.write(0x00, 0x19);
        psg.write(0x04, START | 1000);
        (0..4).for_each(|_| psg.tick());
        assert_eq!(psg.voice(0).ticks, (2048 - 250) * 16);
    }

    #[test]
    fn a_drawn_wave() {
        let mut psg = on();
        // The bank that is not played is written.
        psg.write(0x10, 0x40);
        psg.write(0x30, 0x23F0);
        psg.write(0x10, 0);
        let changes = psg.pattern_changes;
        assert_eq!(psg.wave()[..5], [120, -120, -88, -72, -120]);
        assert_eq!(psg.wave()[..32], psg.wave()[32..]);
        psg.write(0x10, 0x20);
        assert!(psg.pattern_changes > changes);
        assert_eq!(psg.wave()[32..], [-120; 32]);
        psg.write(0x10, 0x80);
        psg.write(0x12, 0x8000);
        psg.write(0x14, START | 2000);
        let voice = psg.voice(2);
        assert_eq!((voice.is_on, voice.ticks, voice.left), (true, 48 * 8, 93));
    }

    #[test]
    fn noise() {
        let mut psg = on();
        psg.write(0x18, 0xF000);
        psg.write(0x1C, START | 0x18);
        assert_eq!(psg.voice(3).ticks, 64);
        assert!(psg.is_metal());
        psg.write(0x1C, START | 0xF7);
        assert_eq!(psg.voice(3).ticks, 0xFFFF);
        let metal = metal();
        assert_eq!(metal[..127], metal[127..254]);
        assert_eq!(metal[..127].iter().filter(|s| **s > 0).count(), 64);
    }
}
