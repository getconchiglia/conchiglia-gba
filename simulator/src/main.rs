//! Runs a game in the hypervisor, on a model of the processor of the DS, and prints what both
//! say. There are no pictures and no sound: melonDS shows those. This knows what melonDS does
//! not: the caches, the 16 MB of the DSi, and what a refused access leaves in the registers.
//!
//! Usage: simulator HYPERVISOR.bin GAME.gba [--dsi] [--seconds N] [--leave] [--keys] [--bottom]
//! [--picture FILE] [--report]
//!
//! `--leave` holds the buttons that leave the game, which then has to end. `--keys` presses those
//! that change the size and the screen, which then have to change. `--bottom` puts the game on the lower screen.
//! `--picture` keeps what the screen shows
//! after a crash, in the format PPM. `--report` prints what would go to the card, if the
//! hypervisor was built with `measure`.

mod cpu;
mod machine;

use cpu::Cpu;
use gba_core::ipc::{
    self, BELOW, Boot, DOWN, HYPERVISOR, LEFT, REPORT, REPORT_LEN, ROM, ROM_KEEP_DS, ROM_KEEP_DSI,
    ROM_ROOM_DS, ROM_ROOM_DSI, SAVE, SHARED, UP, X, Y,
};
use gba_core::{patch, save};
use machine::Machine;
use std::collections::{BTreeMap, BTreeSet};
use std::mem::offset_of;
use std::process::ExitCode;

/// Does what the loader would do.
fn load(machine: &mut Machine, hypervisor: &[u8], rom: &[u8], is_dsi: bool) {
    let copy = |machine: &mut Machine, at: usize, bytes: &[u8]| {
        let at = machine.at(at);
        machine.main[at..at + bytes.len()].copy_from_slice(bytes);
    };
    let (room, keep) = if is_dsi {
        (ROM_ROOM_DSI, ROM_KEEP_DSI)
    } else {
        (ROM_ROOM_DS, ROM_KEEP_DS)
    };
    let here = if rom.len() <= room { rom.len() } else { keep };
    let mut words: Vec<u32> = rom[..here]
        .chunks(4)
        .map(|c| {
            c.iter()
                .rev()
                .fold(0, |sum, byte| sum << 8 | u32::from(*byte))
        })
        .collect();
    let marked = patch::mark(&mut words);
    println!(
        "{} KB of {} in memory, {marked} instructions marked",
        here / 1024,
        rom.len() / 1024
    );
    let bytes: Vec<u8> = words.into_iter().flat_map(u32::to_le_bytes).collect();
    copy(machine, ROM, &bytes);
    copy(machine, HYPERVISOR, hypervisor);
    let (kind, len) = save::detect(rom).unwrap_or(save::UNKNOWN);
    copy(machine, SAVE, &vec![0xFF; len as usize]);
    let boot = SHARED;
    for (field, value) in [
        (offset_of!(Boot, rom_len), rom.len() as u32),
        (offset_of!(Boot, rom_here), here as u32),
        (offset_of!(Boot, save_kind), kind as u32),
        (offset_of!(Boot, save_len), len),
        (offset_of!(Boot, is_dsi), is_dsi.into()),
        (offset_of!(Boot, rom_run_count), 1),
        (offset_of!(Boot, save_run_count), 1),
    ] {
        machine.poke(boot + field, value);
    }
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let is_dsi = arguments.iter().any(|a| a == "--dsi");
    let is_leaving = arguments.iter().any(|a| a == "--leave");
    let is_bottom = arguments.iter().any(|a| a == "--bottom");
    let has_keys = arguments.iter().any(|a| a == "--keys");
    let after = |name| arguments.iter().skip_while(move |a| *a != name).nth(1);
    let seconds = after("--seconds").map_or(60, |a| a.parse().expect("a number of seconds"));
    let picture = after("--picture");
    let [hypervisor, rom] = [0, 1].map(|i| std::fs::read(&arguments[i]).expect(&arguments[i]));
    let mut machine = Machine::new(is_dsi, rom.clone());
    load(&mut machine, &hypervisor, &rom, is_dsi);
    machine.poke(SHARED + offset_of!(Boot, screen), is_bottom.into());

    if is_leaving {
        // L, R, Down and B.
        machine.keys &= !(1 << 9 | 1 << 8 | 1 << 7 | 1 << 1);
    }
    // Nobody holds X or Y. The ARM7 also says which screen it is.
    let mut is_below = is_bottom;
    let below = |is_below| if is_below { BELOW } else { 0 };
    machine.set_other_keys(X | Y | below(is_below));
    let mut cpu = Cpu::new(machine, HYPERVISOR as u32);
    let mut is_good = false;
    let mut shown = 0;
    let mut screens = BTreeSet::new();
    let mut alone = BTreeMap::new();
    let (mut is_moved, mut moves) = (true, BTreeSet::new());
    'run: while cpu.machine.cycles < seconds * 67_027_964
        && !cpu.machine.has_left
        && cpu.machine.stale.len() < 100
    {
        for _ in 0..10_000 {
            cpu.step();
        }
        if has_keys {
            // Left is pressed and released, first while Y is held, when the game must not see it,
            // and then alone, when it must not change the size.
            let frame = cpu.machine.frames;
            let has_y = frame / 16 % 2 == 0;
            let left = if frame / 2 % 2 == 0 { 0 } else { LEFT as u16 };
            // X and down, up alone, X and up, down alone: without X, the game stays where it is.
            let part = frame / 64 % 4;
            let (has_x, wants_below) = (part % 2 == 0, part < 2);
            let arrow = if part % 3 == 0 { DOWN } else { UP } as u16;
            if frame % 64 == 63 && frame > 128 {
                is_moved &= cpu.machine.is_below() == wants_below;
                moves.insert(wants_below);
            }
            cpu.machine.keys = 0x3FF & !left & !arrow;
            let others = if has_x { 0 } else { X } | if has_y { 0 } else { Y };
            is_below = ipc::is_below(is_below, cpu.machine.keys, others);
            cpu.machine.set_other_keys(others | below(is_below));
            let screen = cpu.machine.screen();
            screens.insert(screen);
            if !has_y {
                let sizes: &mut Vec<u32> = alone.entry(frame / 16).or_default();
                if sizes.last() != Some(&screen) {
                    sizes.push(screen);
                }
            }
        }
        while shown < cpu.machine.log.len() {
            let line = &cpu.machine.log[shown];
            shown += 1;
            if !line.starts_with("@@ P ") && !line.starts_with("@@ S ") {
                println!("{line}");
            }
            if line == "@@ END" && !is_leaving {
                is_good = true;
                // Until the report is complete.
                for _ in 0..1_000_000 {
                    cpu.step();
                }
                break 'run;
            }
            if line.starts_with("@@ CRASH") || line.starts_with("@@ PANIC") {
                // Until everything is on the screen.
                for _ in 0..1_000_000 {
                    cpu.step();
                }
                break 'run;
            }
        }
    }
    if has_keys {
        println!("the screen was {screens:x?}");
        is_good &= [0x100, 0xF1].iter().all(|step| screens.contains(step));
        // The last change may still come, but only that.
        is_good &= alone.values().all(|sizes| sizes.len() <= 2);
        println!("it was on {} screens", moves.len());
        is_good &= is_moved && moves.len() == 2;
    }
    let machine = &cpu.machine;
    if let Some(name) = picture {
        std::fs::write(name, machine.still_picture()).expect("a file for the picture");
    }
    is_good |= is_leaving && machine.has_left;
    if !has_keys && machine.is_below() != is_bottom {
        println!("the picture is on the other screen");
        is_good = false;
    }
    if arguments.iter().any(|a| a == "--report") {
        let at = machine.at(REPORT);
        let report = String::from_utf8_lossy(&machine.main[at..at + REPORT_LEN]);
        println!("{}", report.trim_end());
    }
    is_good &= !machine.log.iter().any(|line| line.starts_with("@@ FAIL"));
    println!(
        "{} frames, {} million instructions, {} orders for the sound, {} accesses to nothing",
        machine.frames,
        cpu.count / 1_000_000,
        machine.orders.len(),
        machine.nowhere
    );
    if !machine.stale.is_empty() {
        println!(
            "{} times something old came from a cache:",
            machine.stale.len()
        );
        machine
            .stale
            .iter()
            .take(10)
            .for_each(|line| println!("  {line}"));
        is_good = false;
    }
    if !is_good {
        println!("not good, at {:08x} in state {:08x}", cpu.pc(), cpu.cpsr);
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
