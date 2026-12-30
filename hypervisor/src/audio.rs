//! The sound. The ARM7 plays it: here it is prepared, eight lines of the picture at a time.

use crate::hardware::read8;
use crate::memory::span;
use crate::{Global, io, irq, other, timers};
use core::ptr::write_volatile;
use gba_core::fifo::Pace;
use gba_core::ipc::{RING, order};
use gba_core::lcd::DS_LINES;
use gba_core::psg::{self, Psg, Voice};

/// What games write directly waits here. The GBA has room for 32.
const QUEUE: usize = 64;
/// Without anything to play for so many lines, a stream ends.
const PATIENCE: u32 = 2 * DS_LINES;
/// Of 65536 parts of the time between two steps of the voices, which are 256 in a second, a
/// line lasts this many.
const LINE: u32 = 1066;

/// The register for the volume of everything.
const MASTER: u32 = 0x500;
const LOUD: u16 = 1 << 15 | 127;
/// The mixer of the GBA, and the one that turns it on.
const MIX: usize = 0x82;
const POWER: usize = 0x84;

/// Recorded sounds, from a queue that the game keeps full.
struct Stream {
    pace: Pace,
    is_playing: bool,
    /// The ticks and the volumes that the ARM7 knows.
    ticks: u32,
    levels: [u8; 2],
    /// Where the next samples are, and which channel would copy them.
    source: Option<u32>,
    channel: usize,
    has_interrupts: bool,
    /// Samples since the last interruption, and lines without any.
    taken: u32,
    idle: u32,
    queue: [i8; QUEUE],
    first: usize,
    len: usize,
}

const SILENT: Voice = Voice {
    is_on: false,
    left: 0,
    right: 0,
    ticks: 0,
    duty: 0,
    started: 0,
};

const STREAM: Stream = Stream {
    pace: Pace::NONE,
    is_playing: false,
    ticks: 0,
    levels: [0; 2],
    source: None,
    channel: 0,
    has_interrupts: false,
    taken: 0,
    idle: 0,
    queue: [0; QUEUE],
    first: 0,
    len: 0,
};

struct Voices {
    psg: Psg,
    /// What the ARM7 knows.
    sent: [Voice; 4],
    pattern: u32,
    was_metal: bool,
    /// How much of a step has passed.
    passed: u32,
}

static STREAMS: Global<[Stream; 2]> = Global::new([STREAM; 2]);
static VOICES: Global<Voices> = Global::new(Voices {
    psg: Psg::new(),
    sent: [SILENT; 4],
    pattern: 0,
    was_metal: false,
    passed: 0,
});

pub fn start() {
    // SAFETY: the ARM7 does not play it yet.
    unsafe { write_volatile(other::metal(), psg::metal()) };
}

/// Everything is silent, and the voices are as at the beginning.
pub fn reset() {
    for stream in STREAMS.get() {
        (stream.source, stream.len) = (None, 0);
    }
    VOICES.get().psg = Psg::new();
}

/// While the console is closed.
pub fn pause(is_paused: bool) {
    let volume = if is_paused { 1 << 15 } else { LOUD };
    other::order(order::register(MASTER, volume));
    other::call();
    if !is_paused {
        // Where the ARM7 is now cannot be known, so the streams begin again.
        for stream in STREAMS.get() {
            stream.is_playing = false;
        }
    }
}

pub fn status() -> u16 {
    io::written(POWER) & 0x80 | VOICES.get().psg.heard() as u16
}

/// One of the registers from 0x60 to 0x9F.
pub fn write(at: usize, value: u16) {
    if at == MIX {
        for (stream, empties) in STREAMS.get().iter_mut().zip([1 << 11, 1 << 15]) {
            if value & empties != 0 {
                stream.len = 0;
            }
        }
    }
    VOICES.get().psg.write(at as u32 - psg::FIRST, value);
}

/// The game writes samples by itself.
pub fn push(number: usize, value: u32, count: usize) {
    let stream = &mut STREAMS.get()[number];
    for byte in &value.to_le_bytes()[..count] {
        if stream.len < QUEUE {
            stream.queue[(stream.first + stream.len) % QUEUE] = *byte as i8;
            stream.len += 1;
        }
    }
}

/// A channel for copies begins or ends to fill a queue.
pub fn feed(channel: usize, number: u32, source: Option<u32>, has_interrupts: bool) {
    let stream = &mut STREAMS.get()[number as usize & 1];
    if source.is_some() {
        (stream.source, stream.channel) = (source, channel);
        stream.has_interrupts = has_interrupts;
    } else if stream.channel == channel {
        stream.source = None;
    }
}

/// So many lines have passed.
pub fn tick(lines: u32) {
    let mix = io::written(MIX);
    let has_power = io::written(POWER) & 0x80 != 0;
    let mut is_new = false;
    for (number, stream) in STREAMS.get().iter_mut().enumerate() {
        // For each: the timer, whether it is loud, and the right and the left side.
        let bits = mix >> (8 + number * 4);
        let is_loud = mix >> (2 + number) & 1 != 0;
        let level = |is_on: u16| match (is_on != 0 && has_power, is_loud) {
            (false, _) => 0,
            (true, false) => 64,
            (true, true) => 127,
        };
        let levels = [level(bits & 2), level(bits & 1)];
        is_new |= stream.play(number, usize::from(bits >> 2 & 1), levels, lines);
    }
    is_new |= VOICES.get().play(lines);
    if is_new {
        other::call();
    }
}

impl Stream {
    /// Returns whether there is something for the ARM7 to do.
    fn play(&mut self, number: usize, timer: usize, levels: [u8; 2], lines: u32) -> bool {
        let period = timers::period(timer);
        let has_samples = self.source.is_some() || self.len > 0;
        let mut is_new = false;
        if !self.is_playing {
            let (Some(period), true) = (period, has_samples) else {
                return false;
            };
            for i in 0..RING {
                // SAFETY: inside the ring, which nobody plays now.
                unsafe { write_volatile(other::ring(number).add(i), 0) };
            }
            self.pace = Pace::start(period);
            self.ticks = self.pace.ticks();
            (self.is_playing, self.idle, self.levels) = (true, 0, [0; 2]);
            let start = order::START + number as u32;
            other::order(order::register(start, self.ticks as u16));
            is_new = true;
        }
        for (side, level) in levels.into_iter().enumerate() {
            if self.levels[side] != level {
                self.levels[side] = level;
                let channel = 0x400 + (number + side * 2) as u32 * 16;
                other::order(order::register(channel, level.into()));
                is_new = true;
            }
        }
        if let Some(period) = period.filter(|period| !self.pace.is_at(*period)) {
            self.pace.set(period);
        }
        let count = self.pace.pass(lines);
        self.fill(number, count, period.is_some());
        self.idle = if has_samples { 0 } else { self.idle + lines };
        if self.idle > PATIENCE {
            self.is_playing = false;
            other::order(order::register(order::STOP + number as u32, 0));
            return true;
        }
        let ticks = self.pace.ticks();
        if ticks != self.ticks {
            self.ticks = ticks;
            other::order(order::register(order::PACE + number as u32, ticks as u16));
            is_new = true;
        }
        is_new
    }

    fn fill(&mut self, number: usize, count: u32, is_on: bool) {
        let ring = other::ring(number);
        // Where the samples are now, and how many follow there.
        let mut near = None;
        for _ in 0..count {
            let sample = if !is_on {
                0
            } else if self.len > 0 {
                let sample = self.queue[self.first];
                self.first = (self.first + 1) % QUEUE;
                self.len -= 1;
                sample
            } else if let Some(at) = self.source {
                let (place, room) = match near {
                    Some((place, room)) if room > 0 => (place, room),
                    _ => span(at, false).unwrap_or((0, 0)),
                };
                near = (room > 0).then(|| (place + 1, room - 1));
                self.source = Some(at.wrapping_add(1));
                self.taken += 1;
                if room > 0 { read8(place) as i8 } else { 0 }
            } else {
                0
            };
            // SAFETY: the place is always inside the ring.
            unsafe { write_volatile(ring.add(self.pace.next()), sample) };
        }
        // On the GBA, 16 of them are copied at a time.
        if self.taken >= 16 {
            self.taken %= 16;
            if self.has_interrupts {
                irq::raise(irq::DMA << (self.channel + 1));
            }
        }
    }
}

impl Voices {
    fn play(&mut self, lines: u32) -> bool {
        self.passed += lines * LINE;
        while self.passed >= 1 << 16 {
            self.passed -= 1 << 16;
            self.psg.tick();
        }
        if self.pattern != self.psg.pattern_changes {
            self.pattern = self.psg.pattern_changes;
            // SAFETY: this processor only writes it. The other one may play a few samples of
            // both, as the GBA does.
            unsafe { write_volatile(other::wave(), self.psg.wave()) };
        }
        let mut is_new = false;
        let is_metal = self.psg.is_metal();
        for number in 0..4 {
            let voice = self.psg.voice(number);
            let changes_kind = number == 3 && is_metal != self.was_metal;
            if voice == self.sent[number] && !changes_kind {
                continue;
            }
            is_new = true;
            if changes_kind {
                let old = channel(3, self.was_metal);
                other::order(order::register(old + 2, 0));
                self.was_metal = is_metal;
            }
            let is_restarted = voice.started != self.sent[number].started;
            self.sent[number] = voice;
            send(number, voice, is_metal, is_restarted);
        }
        is_new
    }
}

/// The registers of the channel for a voice. The ARM7 has already told those that play samples
/// where they are.
fn channel(number: usize, is_metal: bool) -> u32 {
    let channel = match number {
        0 => 8,
        1 => 9,
        2 => 4,
        _ if is_metal => 5,
        _ => 14,
    };
    0x400 + channel * 16
}

fn send(number: usize, voice: Voice, is_metal: bool, is_restarted: bool) {
    const ON: u16 = 1 << 15;
    const WAVE: u16 = 3 << 13;
    const SAMPLES: u16 = 1 << 11;
    let channel = channel(number, is_metal);
    let (left, right) = (u32::from(voice.left), u32::from(voice.right));
    // All four voices together are as loud as one stream.
    let volume = (left + right) / 4;
    if !voice.is_on || volume == 0 {
        other::order(order::register(channel + 2, 0));
        return;
    }
    let side = (right * 128 / (left + right)).min(127) as u16;
    let form = match number {
        0 | 1 => WAVE | u16::from(voice.duty) << 8,
        3 if !is_metal => WAVE,
        _ => SAMPLES,
    };
    other::order(order::register(channel, volume as u16));
    other::order(order::register(
        channel + 8,
        (voice.ticks as u16).wrapping_neg(),
    ));
    if is_restarted && form == SAMPLES {
        other::order(order::register(channel + 2, 0));
    }
    other::order(order::register(channel + 2, ON | form | side));
}
