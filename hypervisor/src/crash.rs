//! What to show when the game cannot go on.

use crate::hardware::{self, write16};
use crate::{game, irq, measure, trace, video};
use gba_core::cpu::Regs;
use gba_core::font::{HEIGHT, WIDTH, glyph};

const COLUMNS: usize = 256;
const LEFT: usize = 20;
const LINE_MAX: usize = 34;

struct Page {
    pixels: usize,
    x: usize,
    y: usize,
}

impl Page {
    fn put(&mut self, letter: char) {
        for (y, row) in glyph(letter).into_iter().enumerate() {
            for x in (0..WIDTH).filter(|x| row >> (WIDTH - 1 - x) & 1 != 0) {
                let column = LEFT + self.x * (WIDTH + 1) + x;
                write16(self.pixels + ((self.y + y) * COLUMNS + column) * 2, 0xFFFF);
            }
        }
        self.x += 1;
    }
    fn write(&mut self, text: &str) {
        for word in text.split(' ') {
            if self.x + word.len() > LINE_MAX {
                self.line();
            }
            word.chars().for_each(|letter| self.put(letter));
            self.x += 1;
        }
    }
    fn line(&mut self) {
        (self.x, self.y) = (0, self.y + HEIGHT + 5);
    }
    fn number(&mut self, value: u32) {
        for i in (0..8).rev() {
            let digit = char::from_digit(value >> (i * 4) & 15, 16);
            self.put(digit.unwrap_or('?'));
        }
    }
}

/// The save is still written, and the buttons to leave still work.
pub fn stop(reason: &'static str, regs: &Regs) -> ! {
    trace!("@@ CRASH {reason} {:08x?} {:08x}", regs.r, regs.cpsr);
    measure!(crash(reason, regs));
    let mut page = Page {
        pixels: video::still(),
        x: 0,
        y: 28,
    };
    page.write(reason);
    page.line();
    page.line();
    for (name, value) in game::describe(regs) {
        page.write(name);
        page.x = 7;
        page.number(value);
        page.line();
    }
    page.line();
    page.write("Hold L, R, Down and B to leave.");
    loop {
        hardware::wait();
        irq::serve();
    }
}
