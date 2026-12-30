//! Pictures of all kinds, to be looked at.

use crate::gba::*;

const IO: u32 = 0x0400_0000;
const CONTROL: u32 = IO;
const PALETTE: u32 = 0x0500_0000;
const VRAM: u32 = 0x0600_0000;
const SPRITE_TILES: u32 = 0x0601_0000;
const OAM: u32 = 0x0700_0000;

const fn rgb(r: u32, g: u32, b: u32) -> u16 {
    (r | g << 5 | b << 10) as u16
}

/// Four colors that no picture shows by chance.
const RED: u16 = rgb(31, 0, 0);
const GREEN: u16 = rgb(0, 31, 0);
const BLUE: u16 = rgb(0, 0, 31);
const WHITE: u16 = rgb(31, 31, 31);

pub fn run() {
    tiles();
    lines();
    turned();
    points();
    clear();
}

fn clear() {
    write16(CONTROL, 0x80);
    for (at, len) in [(VRAM, 0x1_8000), (PALETTE, 0x400), (OAM, 0x400)] {
        for i in 0..len / 4 {
            write32(at + i * 4, 0);
        }
    }
    for i in 0..128 {
        write16(OAM + i * 8, 1 << 9);
    }
    for i in 0..0x20 {
        write16(IO + 8 + i * 2, 0);
    }
    for at in [0x20, 0x26, 0x30, 0x36] {
        write16(IO + at, 0x100);
    }
    write16(IO + 0x50, 0);
}

/// A tile with a frame and a diagonal, so that every way of turning it looks different.
fn tile(at: u32, frame: u32, line: u32, has_256: bool) {
    let color = |x: u32, y: u32| {
        if x == 0 || y == 0 {
            frame
        } else if x == y || (x < 4 && y == 6) {
            line
        } else {
            0
        }
    };
    for y in 0..8 {
        if has_256 {
            for x in (0..8).step_by(2) {
                let two = color(x, y) | color(x + 1, y) << 8;
                write16(at + y * 8 + x, two as u16);
            }
        } else {
            let row = (0..8).fold(0, |row, x| row | color(x, y) << (x * 4));
            write32(at + y * 4, row);
        }
    }
}

fn colors() {
    for (i, color) in [rgb(4, 4, 8), RED, GREEN, BLUE, WHITE, rgb(31, 31, 0)]
        .into_iter()
        .enumerate()
    {
        for bank in 0..2 {
            // The second bank is darker.
            let color = if bank == 0 {
                color
            } else {
                color >> 1 & 0x3DEF
            };
            write16(PALETTE + (bank * 16 + i as u32) * 2, color);
            write16(PALETTE + 0x200 + (bank * 16 + i as u32) * 2, color);
        }
    }
}

/// Four layers and sprites of all kinds.
fn tiles() {
    clear();
    colors();
    tile(VRAM + 32, 1, 4, false);
    tile(VRAM + 64, 2, 5, false);
    tile(VRAM + 128, 3, 4, true);
    // The first layer: a column of tiles, each turned in another way.
    for i in 0..20 {
        write16(VRAM + 0x8000 + (i * 32 + i) * 2, (1 | (i & 3) << 10) as u16);
        // The second one, with the darker colors, and moved.
        write16(VRAM + 0x8800 + (i * 32 + 10) * 2, 2 | 1 << 12);
        // The third one has 256 colors.
        write16(VRAM + 0x9000 + (i * 32 + 20) * 2, 2);
    }
    write16(IO + 0x08, 16 << 8);
    write16(IO + 0x0A, 17 << 8 | 1);
    write16(IO + 0x0C, 18 << 8 | 2 | 0x80);
    write16(IO + 0x14, 4);
    write16(IO + 0x16, 3);

    // Sprites: with 16 and 256 colors, turned, and larger than one tile.
    for i in 0..4 {
        tile(SPRITE_TILES + 32 + i * 32, 1 + i, 4, false);
    }
    tile(SPRITE_TILES + 0x200, 2, 4, true);
    let sprite = |n: u32, a: u32, b: u32, c: u32| {
        write16(OAM + n * 8, a as u16);
        write16(OAM + n * 8 + 2, b as u16);
        write16(OAM + n * 8 + 4, c as u16);
    };
    sprite(0, 20, 200, 1);
    sprite(1, 40, 200 | 1 << 12, 1);
    sprite(2, 60, 200 | 1 << 13, 1);
    sprite(3, 80 | 1 << 13, 200, 16);
    sprite(4, 100, 200 | 1 << 14, 1);
    // Twice as large, in a place with room for that.
    sprite(5, 120 | 3 << 8, 200, 1);
    for (i, value) in [0x80, 0, 0, 0x80].into_iter().enumerate() {
        write16(OAM + 6 + i as u32 * 8, value);
    }
    write16(CONTROL, 0x1F40 & !0x800);
    keep_picture(0);

    // Half transparent, and a window that hides the middle.
    write16(IO + 0x50, 1 << 6 | 1 | 0x3F << 8);
    write16(IO + 0x52, 8 | 8 << 8);
    write16(IO + 0x40, 60 << 8 | 180);
    write16(IO + 0x44, 60 << 8 | 100);
    write16(IO + 0x48, 0x30);
    write16(IO + 0x4A, 0x3F);
    write16(CONTROL, 0x3740);
    keep_picture(1);
    write16(CONTROL, 0x80);
}

fn on_line_end() {
    let line = read16(IO + 6);
    // Each line moves, and has a color of its own.
    write16(IO + 0x10, line.wrapping_mul(2) & 0x1FF);
    write16(PALETTE, line >> 3 & 31);
}

/// The picture changes while it is drawn: by the game, and by copies.
fn lines() {
    clear();
    colors();
    tile(VRAM + 32, 2, 4, false);
    for i in 0..1024 {
        write16(VRAM + 0x8000 + i * 2, u16::from(i % 8 == 0));
    }
    write16(IO + 0x08, 16 << 8);
    write16(CONTROL, 0x100);
    set_line_end(Some(on_line_end));
    write16(IO + 0x04, 1 << 3 | 1 << 4);
    write16(IO + 0x200, 3);
    keep_picture(2);
    write16(IO + 0x04, 1 << 3);
    write16(IO + 0x200, 1);
    set_line_end(None);

    // A wave.
    let table = room();
    for i in 0..160 {
        let x = i % 32;
        write16(table + i * 2, if x < 16 { x } else { 32 - x } as u16);
    }
    write16(PALETTE, rgb(4, 4, 8));
    set_line_end(None);
    for _ in 0..4 {
        wait_for_frame();
        write32(IO + 0xB8, 0);
        copy_each_line(table);
    }
    keep_wave(table);
}

/// The first channel copies two bytes after each line.
fn copy_each_line(table: u32) {
    write16(IO + 0xBA, 0);
    write16(IO + 0x10, read16(table));
    write32(IO + 0xB0, table + 2);
    write32(IO + 0xB4, IO + 0x10);
    write16(IO + 0xB8, 1);
    write16(IO + 0xBA, 1 << 15 | 2 << 12 | 1 << 9 | 2 << 5);
}

fn keep_wave(table: u32) {
    // Begins again in every frame, as games do.
    for _ in 0..HOLD.max(3) {
        wait_for_frame();
        copy_each_line(table);
    }
    keep_picture_now(3);
    write16(IO + 0xBA, 0);
}

/// Layers that turn.
fn turned() {
    clear();
    colors();
    for x in 0..8 {
        tile(VRAM + 64 + x * 64, 1 + x % 4, 4, true);
    }
    for y in 0..16 {
        for x in (0..16).step_by(2) {
            let two = |x: u32| if x == y || y == 0 { 1 + x % 4 } else { 0 };
            let tiles = two(x) | two(x + 1) << 8;
            write16(VRAM + 0x8000 + y * 16 + x, tiles as u16);
            write16(VRAM + 0x8800 + y * 16 + x, tiles as u16);
        }
    }
    write16(IO + 0x0C, 16 << 8);
    write16(IO + 0x0E, 17 << 8 | 1 << 13 | 1);
    // Turned by 30 degrees, and half as large.
    for (i, value) in [0xDE_i16, 0x80, -0x80, 0xDE].into_iter().enumerate() {
        write16(IO + 0x20 + i as u32 * 2, value as u16);
    }
    write32(IO + 0x28, (-20_i32 * 256) as u32);
    write32(IO + 0x2C, 10 * 256);
    write16(IO + 0x30, 0x200);
    write16(IO + 0x36, 0x200);
    write16(CONTROL, 0x0C02);
    keep_picture(4);
    write16(CONTROL, 0x0401);
    keep_picture(5);
}

/// The color of a point in a picture of this size, with a frame all around, since mistakes show
/// at the edges.
fn color(x: u32, y: u32, width: u32, height: u32) -> u16 {
    if x == 0 || y == 0 || x == width - 1 || y == height - 1 {
        WHITE
    } else if x == y {
        RED
    } else {
        rgb(x * 31 / width, y * 31 / height, 8)
    }
}

fn large() {
    for y in 0..160 {
        for x in 0..240 {
            write16(VRAM + (y * 240 + x) * 2, color(x, y, 240, 160));
        }
    }
    write16(CONTROL, 0x0403);
}

/// How a picture gets to the screen.
pub fn sizes() {
    clear();
    large();
    keep_sizes(20);
}

/// Pictures made of points.
fn points() {
    clear();
    large();
    keep_picture(6);

    clear();
    colors();
    for page in 0..2 {
        for y in 0..160 {
            for x in (0..240).step_by(2) {
                let color = |x: u32| {
                    if x == 0 || y == 0 || x == 239 || y == 159 {
                        4
                    } else if x == y + page * 80 {
                        1
                    } else {
                        u16::from((x / 16 + y / 16) % 2 == page) * 3
                    }
                };
                let two = color(x) | color(x + 1) << 8;
                write16(VRAM + page * 0xA000 + y * 240 + x, two);
            }
        }
    }
    // With a sprite, whose tiles are the second half of that memory.
    tile(SPRITE_TILES + 512 * 32, 2, 5, false);
    write16(OAM, 50);
    write16(OAM + 2, 50);
    write16(OAM + 4, 512);
    write16(CONTROL, 0x1444);
    keep_picture(7);
    write16(CONTROL, 0x1454);
    keep_picture(8);
    // Half as large.
    write16(IO + 0x20, 0x200);
    write16(IO + 0x26, 0x200);
    keep_picture(9);

    clear();
    for y in 0..128 {
        for x in 0..160 {
            write16(VRAM + 0xA000 + (y * 160 + x) * 2, color(x, y, 160, 128));
        }
    }
    write16(CONTROL, 0x0415);
    keep_picture(10);
}
