//! Messages that emulators print. Without the feature `trace`, there are none.

#[macro_export]
macro_rules! trace {
    ($($argument:tt)*) => {
        #[cfg(feature = "trace")]
        $crate::trace::print(format_args!($($argument)*));
    };
}

#[cfg(feature = "trace")]
pub fn print(text: core::fmt::Arguments) {
    use core::fmt::Write;

    /// Emulators print the text whose address is written here.
    const PRINT: usize = 0x04FF_FA10;

    struct Line {
        bytes: [u8; 1024],
        len: usize,
    }
    impl Write for Line {
        fn write_str(&mut self, text: &str) -> core::fmt::Result {
            for byte in text.bytes() {
                if self.len < self.bytes.len() - 2 {
                    self.bytes[self.len] = byte;
                    self.len += 1;
                }
            }
            Ok(())
        }
    }
    static LINE: crate::Global<Line> = crate::Global::new(Line {
        bytes: [0; 1024],
        len: 0,
    });
    let line = LINE.get();
    line.len = 0;
    let _ = line.write_fmt(text);
    line.bytes[line.len] = b'\n';
    line.bytes[line.len + 1] = 0;
    crate::hardware::write32(PRINT, line.bytes.as_ptr() as u32);

    // An emulator that writes to a file keeps the last part until there is more.
    let is_last = ["@@ END", "@@ CRASH", "@@ PANIC"]
        .iter()
        .any(|last| line.bytes.starts_with(last.as_bytes()));
    if is_last {
        const FILLER: &core::ffi::CStr =
            c"................................................................\n";
        for _ in 0..1024 {
            crate::hardware::write32(PRINT, FILLER.as_ptr() as u32);
        }
    }
}

/// What the game says, in the way that mGBA has made common: the text goes here, and is
/// printed when this register is written.
#[cfg(any(feature = "trace", feature = "measure"))]
const TEXT: u32 = 0x04FF_F600;
#[cfg(any(feature = "trace", feature = "measure"))]
const SEND: u32 = 0x04FF_F700;
/// Not known to mGBA: prints the picture on the screen.
#[cfg(feature = "trace")]
const PICTURE: u32 = 0x04FF_F7F0;
/// Prints what is heard, with a sample for each 1024 cycles.
#[cfg(feature = "trace")]
const SOUND: u32 = 0x04FF_F7F4;
/// Prints the screen in each size, and stops.
#[cfg(feature = "trace")]
const SIZES: u32 = 0x04FF_F7F8;
/// Leaves the game.
#[cfg(feature = "trace")]
const LEAVE: u32 = 0x04FF_F7F6;
#[cfg(any(feature = "trace", feature = "measure"))]
static SAID: crate::Global<[u8; 256]> = crate::Global::new([0; 256]);

/// Returns whether the address belongs to the log.
#[cfg(any(feature = "trace", feature = "measure"))]
pub fn log8(at: u32, value: u8) -> bool {
    let is_text = at & 0xFFFF_FF00 == TEXT;
    if is_text {
        SAID.get()[(at & 0xFF) as usize] = value;
    }
    is_text
}

#[cfg(any(feature = "trace", feature = "measure"))]
#[inline(never)]
pub fn log(at: u32, value: u16) -> bool {
    match at {
        SEND => {
            let said = SAID.get();
            let len = said.iter().position(|byte| *byte == 0).unwrap_or(255);
            let text = core::str::from_utf8(&said[..len]).unwrap_or("?");
            trace!("{text}");
            crate::measure!(said(text));
        }
        #[cfg(feature = "trace")]
        PICTURE => print_picture(value),
        #[cfg(feature = "trace")]
        SOUND => print_sound(value),
        #[cfg(feature = "trace")]
        SIZES => print_sizes(value),
        #[cfg(feature = "trace")]
        LEAVE => crate::other::leave(),
        _ => {
            if at < 0x04FF_0000 {
                return false;
            }
            let [low, high] = value.to_le_bytes();
            log8(at, low);
            log8(at + 1, high);
        }
    }
    true
}

/// Each line of the picture is four of the log.
#[cfg(feature = "trace")]
fn print_picture(number: u16) {
    print_points(number, crate::video::finished(), 240, 160);
}

#[cfg(feature = "trace")]
fn print_points(number: u16, first: usize, width: usize, height: usize) {
    struct Points(usize, usize);
    impl core::fmt::Display for Points {
        fn fmt(&self, to: &mut core::fmt::Formatter) -> core::fmt::Result {
            let mut points = (0..self.1).map(|x| crate::hardware::read16(self.0 + x * 2));
            points.try_for_each(|point| write!(to, "{point:04x}"))
        }
    }
    let part = width / 4;
    for piece in 0..height * 4 {
        let (y, x) = (piece / 4, piece % 4 * part);
        let points = Points(first + y * 512 + x * 2, part);
        trace!("@@ P {number} {y} {x} {points}");
    }
}

/// Both ways to show a picture have to look the same.
#[cfg(feature = "trace")]
fn print_sizes(number: u16) {
    crate::video::show_sizes(|size, layer, sprites| {
        let read = crate::hardware::read16;
        let is_wrong = |i: &usize| read(layer + i * 2) != read(sprites + i * 2);
        let wrong = (0..256 * 192).filter(is_wrong).count();
        if wrong == 0 {
            trace!("@@ ok size {size}");
        } else {
            trace!("@@ FAIL size {size}: {wrong} points");
        }
        print_points(number + size as u16, layer, 256, 192);
    });
}

#[cfg(feature = "trace")]
fn print_sound(number: u16) {
    use crate::hardware::{VCOUNT, forget, read16};
    use crate::{irq, other};
    use gba_core::ipc::{RECORDING, RECORDING_LEN, order};

    struct Samples(usize);
    impl core::fmt::Display for Samples {
        fn fmt(&self, to: &mut core::fmt::Formatter) -> core::fmt::Result {
            (0..64).try_for_each(|i| write!(to, "{:04x}", read16(self.0 + i * 2)))
        }
    }
    other::order(order::register(order::RECORD, 1024));
    other::call();
    // It takes a quarter of a second, during which the sound has to go on.
    irq::with_interrupts(|| {
        for _ in 0..18 {
            while read16(VCOUNT) != 0 {}
            while read16(VCOUNT) == 0 {}
        }
    });
    forget(RECORDING, RECORDING_LEN * 2);
    for i in (0..RECORDING_LEN).step_by(64) {
        trace!("@@ S {number} {i} {}", Samples(RECORDING + i * 2));
    }
}
