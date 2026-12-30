//! Where the picture of the GBA goes on the screen, which is larger: 256 by 192 points instead
//! of 240 by 160.
//!
//! One picture in two is shown as a layer, and the other as sprites. Both can be enlarged by the
//! console while it draws, so it takes no time from the game. Points are repeated, never mixed.
//! The two have to repeat the same ones, or the picture would tremble. That is hard for the
//! sprites: each is enlarged around its middle, which has to be one of the points that both
//! repeat, and their memory only allows them to begin at multiples of 8.
//!
//! - Across, 17 points for each 16: 254 in all. The sprites overlap, because each one is wrong
//!   in one place, which has to be below the one before.
//! - Down, 8 lines for each 7: 183 in all. The sprites touch without overlapping, since the
//!   console can only draw so many of their points in a line.

/// What the sprites of a line take, in cycles of the console, may not be more than this.
#[cfg(test)]
const CYCLES: usize = 1210;

pub const SPRITES: usize = 24;
/// A sprite may begin above the picture, so there must be something before it: the picture is
/// this many lines, and bytes, after the beginning of its memory.
pub const BEFORE: usize = 64;
pub const BEFORE_LEN: usize = BEFORE * 512;

/// Each line has these, from the one on top to the one at the bottom.
const COLUMNS: usize = 8;
const HIDDEN: [u16; 3] = [1 << 9, 0, 0];
/// Made of points of 15 bits, all of them solid.
const POINTS: u16 = 3 << 10;
const SOLID: u16 = 15 << 12;
const TURNED: u16 = 1 << 8;
const TALL: u16 = 2 << 14;
const LARGE: u16 = 3 << 14;

pub struct View {
    /// How far the layer goes in the picture with each point and each line, in units of 1/256.
    pub step: [u16; 2],
    /// Where in its memory it begins.
    pub start: [i32; 2],
    /// Nothing is shown outside: the first, and the one after the last.
    pub across: [u8; 2],
    pub down: [u8; 2],
    /// The first three registers of each sprite.
    pub sprites: [[u16; 3]; SPRITES],
    /// The two ways in which they are enlarged.
    pub turns: [[u16; 2]; 2],
}

pub static FULL: View = {
    const ACROSS: u16 = 241;
    const DOWN: u16 = 224;
    let mut sprites = [HIDDEN; SPRITES];
    let mut i = 0;
    while i < SPRITES {
        let (row, column) = (i / COLUMNS, i % COLUMNS);
        // Its middle shows line 24, 80 or 136.
        let y = row * 64;
        let line = BEFORE + row * 56 - 8;
        sprites[i] = if column < COLUMNS - 1 {
            // Its middle shows point 32, 64 and so on, each of them after the 17 for each 16.
            let from = column * 32;
            sprite(from + column * 2 + 2, y, from, line, TURNED, 0)
        } else {
            // The first point, which none of the others can reach. The rest is below them.
            sprite(1, y, 0, line, TURNED | TALL, 1)
        };
        i += 1;
    }
    View {
        step: [ACROSS, DOWN],
        start: [-2, BEFORE as i32 * 256 - 1008],
        across: [1, 255],
        down: [5, 188],
        sprites,
        turns: [[ACROSS, DOWN], [0x100, DOWN]],
    }
};

/// Each point once, in the middle of the screen.
pub static ORIGINAL: View = {
    const LEFT: usize = 8;
    const TOP: usize = 16;
    let mut sprites = [HIDDEN; SPRITES];
    let mut i = 0;
    while i < 12 {
        let (x, y) = (i % 4 * 64, i / 4 * 64);
        sprites[i] = sprite(LEFT + x, TOP + y, x, BEFORE + y, 0, 0);
        i += 1;
    }
    View {
        step: [0x100; 2],
        start: [LEFT as i32 * -256, (BEFORE as i32 - TOP as i32) * 256],
        across: [LEFT as u8, LEFT as u8 + 240],
        down: [TOP as u8, TOP as u8 + 160],
        sprites,
        turns: [[0x100; 2]; 2],
    }
};

/// Of 64 by 64 points, or half as wide, with its corner here on the screen and there in memory.
const fn sprite(x: usize, y: usize, from: usize, line: usize, kind: u16, turn: u16) -> [u16; 3] {
    assert!(from.is_multiple_of(8) && line.is_multiple_of(8));
    [
        y as u16 | kind | POINTS,
        x as u16 | turn << 9 | LARGE,
        (line * 4 + from / 8) as u16 | SOLID,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    type Point = Option<(usize, usize)>;

    /// The memory holds a line of 256 points after the other. What was written is solid.
    fn written(address: usize) -> Point {
        let at = address.checked_sub(BEFORE_LEN)? / 2;
        (at < 256 * 192).then_some((at % 256, at / 256))
    }

    /// What the console shows of the layer.
    fn layer(view: &View, x: usize, y: usize) -> Point {
        let at = |i: usize, screen: usize| {
            let at = view.start[i] + screen as i32 * i32::from(view.step[i]);
            usize::try_from(at >> 8).ok().filter(|at| *at < 256)
        };
        written((at(1, y)? * 256 + at(0, x)?) * 2)
    }

    /// The point of a sprite that is shown here, if it reaches it, and its cost for the line.
    fn seen(view: &View, [a, b, c]: [u16; 3], x: usize, y: usize) -> (usize, Point) {
        let is_turned = a & TURNED != 0;
        if !is_turned && a & 1 << 9 != 0 {
            return (0, None);
        }
        assert_eq!((a & 3 << 10, b & LARGE, c & 0xF000), (POINTS, LARGE, SOLID));
        let (width, height) = (if a & TALL != 0 { 32 } else { 64 }, 64);
        let down = (y + 256 - usize::from(a & 0xFF)) % 256;
        if down >= height {
            return (0, None);
        }
        let cost = if is_turned { 10 + width * 2 } else { width };
        let across = (x + 512 - usize::from(b & 0x1FF)) % 512;
        if across >= width {
            return (cost, None);
        }
        let step = if is_turned {
            view.turns[usize::from(b >> 9 & 31)]
        } else {
            [0x100; 2]
        };
        let inside = |at: usize, len: usize, step: u16| {
            let half = len as i32 / 2;
            let at = (((at as i32 - half) * i32::from(step)) >> 8) + half;
            usize::try_from(at).ok().filter(|at| *at < len)
        };
        let point = || {
            let (s, t) = (
                inside(across, width, step[0])?,
                inside(down, height, step[1])?,
            );
            let first = usize::from(c & 0x1F) * 0x10 + usize::from(c & 0x3E0) * 0x80;
            written(first + t * 512 + s * 2)
        };
        (cost, point())
    }

    /// The whole screen, both ways.
    fn check(view: &View) -> Vec<Vec<(usize, usize)>> {
        let rows = usize::from(view.down[0])..usize::from(view.down[1]);
        rows.map(|y| {
            let cost: usize = view.sprites.iter().map(|it| seen(view, *it, 0, y).0).sum();
            assert!(cost <= CYCLES, "{cost} cycles in line {y}");
            let points = usize::from(view.across[0])..usize::from(view.across[1]);
            points
                .map(|x| {
                    let first = view.sprites.iter().find_map(|it| seen(view, *it, x, y).1);
                    let point = layer(view, x, y);
                    assert_eq!(first, point, "at {x}, {y}");
                    point.expect("something is shown")
                })
                .collect()
        })
        .collect()
    }

    #[test]
    fn shows_each_point_once() {
        let screen = check(&ORIGINAL);
        assert_eq!((screen.len(), screen[0].len()), (160, 240));
        for (y, line) in screen.iter().enumerate() {
            assert!(line.iter().enumerate().all(|(x, point)| *point == (x, y)));
        }
    }

    #[test]
    fn fills_the_screen() {
        let screen = check(&FULL);
        assert_eq!((screen.len(), screen[0].len()), (183, 254));
        // All of them, in order, none more than twice, and as regularly as possible.
        let regular = |all: Vec<usize>, len: usize, every: usize| {
            assert_eq!((all[0], all[all.len() - 1]), (0, len - 1));
            assert!(all.windows(2).all(|two| two[1] - two[0] <= 1));
            let twice = all.windows(2).filter(|two| two[0] == two[1]);
            let twice: Vec<_> = twice.map(|two| two[0]).collect();
            let is_regular = |two: &[usize]| (every..=every + 1).contains(&(two[1] - two[0]));
            assert!(twice.windows(2).all(is_regular), "{twice:?}");
        };
        regular(screen[0].iter().map(|point| point.0).collect(), 240, 16);
        regular(screen.iter().map(|line| line[0].1).collect(), 160, 7);
        // The lines are all alike.
        for line in &screen {
            assert!(
                line.iter()
                    .zip(&screen[0])
                    .all(|(a, b)| a.0 == b.0 && a.1 == line[0].1)
            );
        }
    }
}
