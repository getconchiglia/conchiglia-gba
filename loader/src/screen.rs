//! A few lines of text and a bar, while there is something to wait for.

use crate::ffi;
use core::ptr::write_volatile;
use gba_core::font::{HEIGHT, WIDTH, glyph};

const PIXELS: *mut u16 = 0x0680_0000 as *mut u16;
const COLUMNS: usize = 256;
const ROWS: usize = 192;
const MARGIN: usize = 16;
const STEP_X: usize = WIDTH + 1;
const STEP_Y: usize = HEIGHT + 5;
const LINE_MAX: usize = (COLUMNS - 2 * MARGIN) / STEP_X;

const BLACK: u16 = 0x8000;
const WHITE: u16 = 0xFFFF;
const GREY: u16 = 0x8000 | 9 << 10 | 9 << 5 | 9;

const BAR_TOP: usize = 150;
const BAR_HEIGHT: usize = 6;

pub struct Screen {
    x: usize,
    y: usize,
    /// How long the bar is, and when it began.
    bar: usize,
    began: u32,
    seconds: u32,
}

fn register(at: usize, value: u32) {
    // SAFETY: only called with registers of the screens, which nobody else uses here.
    unsafe { write_volatile((0x0400_0000 + at) as *mut u32, value) }
}

fn fill(left: usize, top: usize, width: usize, height: usize, color: u16) {
    for y in top..(top + height).min(ROWS) {
        for x in left..(left + width).min(COLUMNS) {
            // SAFETY: inside the picture.
            unsafe { write_volatile(PIXELS.add(y * COLUMNS + x), color) }
        }
    }
}

impl Screen {
    pub fn new() -> Self {
        // One screen shows the first bank of the video memory as it is, the other is black.
        register(0x1000, 1 << 16);
        register(0x106C, 2 << 14 | 16);
        register(0x006C, 0);
        // SAFETY: this bank belongs to the processor now.
        unsafe { write_volatile(0x0400_0240 as *mut u8, 0x80) };
        let mut screen = Self {
            x: 0,
            y: 0,
            bar: 0,
            began: 0,
            seconds: 0,
        };
        screen.choose(false);
        screen.clear();
        register(0, 2 << 16);
        screen
    }

    pub fn choose(&mut self, is_bottom: bool) {
        register(0x304, 0x0203 | u32::from(!is_bottom) << 15);
    }

    pub fn clear(&mut self) {
        fill(0, 0, COLUMNS, ROWS, BLACK);
        (self.x, self.y, self.bar) = (0, MARGIN, 0);
    }

    pub fn line(&mut self) {
        (self.x, self.y) = (0, self.y + STEP_Y);
    }

    /// Breaks the lines between words.
    pub fn write(&mut self, text: &str) {
        ffi::log(text);
        for word in text.split(' ') {
            let len = word.chars().count();
            if self.x > 0 && self.x + len > LINE_MAX {
                self.line();
            }
            for letter in word.chars() {
                if self.x == LINE_MAX {
                    self.line();
                }
                self.put(letter);
            }
            self.x += usize::from(self.x > 0);
        }
    }

    fn put(&mut self, letter: char) {
        for (y, row) in glyph(letter).into_iter().enumerate() {
            for x in 0..WIDTH {
                let is_lit = row >> (WIDTH - 1 - x) & 1 != 0;
                let left = MARGIN + self.x * STEP_X + x;
                fill(left, self.y + y, 1, 1, if is_lit { WHITE } else { BLACK });
            }
        }
        self.x += 1;
    }

    /// Writes the picture to the log: see tests/pictures.py.
    #[cfg(feature = "trace")]
    pub fn print(&self, number: usize) {
        use core::fmt::Write;
        for piece in 0..ROWS * 4 {
            let (y, x) = (piece / 4, piece % 4 * 64);
            let mut text = crate::Text::<300>::new();
            let _ = write!(text, "@@ P {number} {y} {x} ");
            for i in 0..64 {
                // SAFETY: inside the picture.
                let color = unsafe { PIXELS.add(y * COLUMNS + x + i).read_volatile() };
                let _ = write!(text, "{color:04x}");
            }
            ffi::print(text.get());
        }
    }

    /// How much is done, and how long the rest will take.
    pub fn progress(&mut self, done: usize, total: usize) {
        const FULL: usize = COLUMNS - 2 * MARGIN;
        if done == 0 {
            self.began = ffi::ticks();
            self.seconds = u32::MAX;
            fill(MARGIN, BAR_TOP, FULL, BAR_HEIGHT, GREY);
            return;
        }
        // In 64 KB, for the lengths not to overflow.
        let bar = ((done >> 9) * FULL / (total >> 9).max(1)).min(FULL);
        fill(
            MARGIN + self.bar,
            BAR_TOP,
            bar - self.bar,
            BAR_HEIGHT,
            WHITE,
        );
        self.bar = bar;
        let passed = ffi::ticks().wrapping_sub(self.began) / (ffi::TICKS / 16);
        let left = passed * (total.saturating_sub(done) >> 9) as u32 / (done >> 9).max(1) as u32;
        let seconds = left.div_ceil(16);
        // Not at the beginning, when it cannot be known.
        if passed >= 8 && seconds != self.seconds && seconds > 0 {
            self.seconds = seconds;
            let (x, y) = (self.x, self.y);
            (self.x, self.y) = (0, BAR_TOP + BAR_HEIGHT + STEP_Y / 2);
            fill(0, self.y, COLUMNS, HEIGHT, BLACK);
            let mut digits = [0; 10];
            let mut rest = seconds;
            let mut len = 0;
            while rest > 0 {
                digits[len] = b'0' + (rest % 10) as u8;
                rest /= 10;
                len += 1;
            }
            for digit in digits[..len].iter().rev() {
                self.put(char::from(*digit));
            }
            self.x += 1;
            self.write("s left");
            (self.x, self.y) = (x, y);
        }
    }
}
