//! Where the picture of the GBA is in that of the DS.
//!
//! Both draw their lines one after the other, but the DS has 263 of them, each a little shorter,
//! and the GBA 228. The lines that can be seen match one to one, since many games change the
//! picture between two of them. What follows is stretched. A frame lasts nearly as long.

/// Lines that can be seen, and lines in all.
pub const HEIGHT: u32 = 160;
pub const LINES: u32 = 228;
pub const DS_LINES: u32 = 263;
/// How long a frame lasts on both, in cycles of the GBA.
pub const FRAME: u32 = 280_896;
pub const DS_FRAME: u32 = DS_LINES * DS_LINE;
pub const DS_LINE: u32 = 1065;

const fn gba_line(line: u32) -> u32 {
    if line < HEIGHT {
        line
    } else {
        HEIGHT + (line - HEIGHT) * (LINES - HEIGHT) / (DS_LINES - HEIGHT)
    }
}

/// The line of the GBA for each one of the DS.
pub static GBA_LINE: [u8; DS_LINES as usize] = {
    let mut lines = [0; DS_LINES as usize];
    let mut i = 0;
    while i < lines.len() {
        lines[i] = gba_line(i as u32) as u8;
        i += 1;
    }
    lines
};

/// The first line of the DS for one of the GBA. Games may wait for one that does not exist.
pub fn ds_line(line: u32) -> Option<u32> {
    match line {
        0..HEIGHT => Some(line),
        HEIGHT..LINES => {
            Some(HEIGHT + ((line - HEIGHT) * (DS_LINES - HEIGHT)).div_ceil(LINES - HEIGHT))
        }
        _ => None,
    }
}

/// Whether the picture is made of points instead of tiles.
pub fn is_bitmap(control: u16) -> bool {
    matches!(control & 7, 3..=5)
}

/// The register that controls the picture. The bits for the DS are in other places, and what
/// it calls mode 2 can do both 1 and 2 of the GBA.
pub fn control(gba: u16) -> u32 {
    let gba = u32::from(gba);
    let (mode, layers) = match gba & 7 {
        0 => (0, 0x0F00),
        1 => (2, 0x0700),
        2 => (2, 0x0C00),
        3..=5 => (5, 0x0400),
        // Nothing but the sprites.
        _ => (0, 0),
    };
    let sprites_in_a_row = gba >> 6 & 1;
    let more_time = gba >> 5 & 1;
    mode | sprites_in_a_row << 4
        | gba & 0x80
        | gba & layers
        | gba & 0xF000
        // The picture is shown.
        | 1 << 16
        | more_time << 23
}

/// The register of a layer. The DS uses bits that mean nothing on the GBA.
pub fn layer(number: usize, gba: u16) -> u16 {
    gba & if number < 2 { 0xDFCF } else { 0xFFCF }
}

/// The layer for pictures made of points.
///
/// A line of the GBA has 240 points, one after the other in memory, but the DS only knows
/// layers as wide as a power of two. With 256, line `y` begins 16 points to the left of where
/// the one before did. That is a slanted picture, which the DS can draw: every point goes one to
/// the right and 1/256 down, so that the row changes just where the line goes around.
pub struct Slant {
    /// How the place in memory changes with each point and with each line.
    pub a: i16,
    pub b: i16,
    pub c: i16,
    pub d: i16,
}

pub const fn slant(width: u32) -> Slant {
    Slant {
        a: 0x100,
        b: (width as i32 - 256) as i16 * 256,
        c: 1,
        d: width as i16,
    }
}

/// Where the point with this number is, in units of 1/256.
pub fn slant_start(point: u32) -> (i32, i32) {
    (((point & 0xFF) << 8) as i32, point as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_match() {
        assert_eq!(
            GBA_LINE[..160],
            core::array::from_fn::<u8, 160, _>(|i| i as u8)
        );
        assert_eq!((GBA_LINE[160], GBA_LINE[262]), (160, 227));
        assert!(GBA_LINE.windows(2).all(|two| two[1] - two[0] <= 1));
        for line in 0..LINES {
            let ds = ds_line(line).unwrap() as usize;
            assert_eq!(u32::from(GBA_LINE[ds]), line);
            assert!(ds == 0 || u32::from(GBA_LINE[ds - 1]) < line);
        }
        assert_eq!(ds_line(228), None);
    }

    #[test]
    fn controls_the_picture() {
        assert_eq!(control(0x0F00), 0x0001_0F00);
        assert_eq!(control(0x1F41), 0x0001_1712);
        assert_eq!(control(0x1F42), 0x0001_1C12);
        assert_eq!(control(0x1F04), 0x0001_1405);
        assert_eq!(control(0x0F07), 0x0001_0000);
        assert_eq!(control(0xE0A0), 0x0081_E080);
        assert_eq!(layer(0, 0xFFFF), 0xDFCF);
        assert_eq!(layer(2, 0xFFFF), 0xFFCF);
    }

    #[test]
    fn slanted_pictures_are_straight() {
        for (width, height, first) in [(240, 160, 0), (240, 160, 0x2000), (160, 128, 0x5000)] {
            let Slant { a, b, c, d } = slant(width);
            let [a, b, c, d] = [a, b, c, d].map(i32::from);
            let (start_x, start_y) = slant_start(first);
            for y in 0..height {
                for x in 0..width as i32 {
                    let column = (start_x + a * x + b * y) >> 8 & 0xFF;
                    let row = (start_y + c * x + d * y) >> 8 & 0xFF;
                    let point = row * 256 + column;
                    assert_eq!(point, first as i32 + y * width as i32 + x);
                }
            }
        }
    }
}
