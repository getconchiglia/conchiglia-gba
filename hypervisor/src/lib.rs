//! Lets a game of the Game Boy Advance run directly on the ARM9, and does for it what the
//! console does not have, or has in another form.
//!
//! The game runs with fewer rights than this program. It finds its own memory where it expects
//! it, and the processor stops at everything else: the module [`entry`] is where it goes then.

#![no_std]
// One processor and one thread: see `Global`.
#![allow(clippy::mut_from_ref)]

mod audio;
mod calls;
mod crash;
mod dma;
mod entry;
mod far;
mod game;
mod hardware;
mod io;
mod irq;
#[cfg(feature = "measure")]
mod measure;
mod memory;
mod other;
mod rom;
mod saves;
mod timers;
mod trace;
mod video;

use core::cell::UnsafeCell;
use gba_core::cpu::{self, Regs};
use gba_core::ipc::{Boot, SHARED, Shared};
use gba_core::patch;
use memory::{CartridgeFirst, Memory};

/// Something for [`measure`], which is not there without the feature.
#[macro_export]
macro_rules! measure {
    ($($call:tt)*) => {
        #[cfg(feature = "measure")]
        $crate::measure::$($call)*;
    };
}

/// A variable of this program.
///
/// Nothing runs at the same time, but an interrupt can come while the program waits for the
/// card or does something long: see [`irq::with_interrupts`]. What is used there and in the
/// interrupts is read again afterwards.
pub struct Global<T>(UnsafeCell<T>);

// SAFETY: there is only one thread.
unsafe impl<T> Sync for Global<T> {}

impl<T> Global<T> {
    pub const fn new(value: T) -> Self {
        Self(UnsafeCell::new(value))
    }

    #[inline(always)]
    pub fn get(&self) -> &mut T {
        // SAFETY: references are only kept for the few lines that use them, and never while
        // another module is called that uses the same variable.
        unsafe { &mut *self.0.get() }
    }
}

/// What the loader has left.
pub fn boot() -> &'static Boot {
    // SAFETY: nobody writes it any more.
    unsafe { &(*(SHARED as *const Shared)).boot }
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    hardware::reset();
    rom::start();
    saves::start();
    audio::start();
    video::start();
    measure!(start());
    trace!("@@ START");
    game::reset(0);
    unsafe extern "C" {
        fn resume() -> !;
    }
    // SAFETY: the registers of the game are filled in.
    unsafe { resume() }
}

/// The game touched memory that is not there, and `op` is the instruction.
#[unsafe(link_section = ".itcm")]
#[unsafe(no_mangle)]
extern "C" fn on_data(regs: &mut Regs, op: u32) {
    measure!(enter(measure::Kind::Memory));
    carry_out(regs, op);
}

#[unsafe(link_section = ".itcm")]
#[inline(never)]
fn carry_out(regs: &mut Regs, op: u32) {
    let is_done = if regs.is_thumb() {
        cpu::thumb(regs, &mut Memory, op)
    } else {
        cpu::arm(regs, &mut Memory, op)
    };
    if !is_done {
        crash::stop("The game did something unknown to memory.", regs);
    }
    irq::deliver(regs);
    measure!(leave_or_report());
}

/// The same when it only reads, as it does most often: nearly always from the cartridge.
#[unsafe(link_section = ".itcm")]
#[unsafe(no_mangle)]
extern "C" fn on_thumb_load(regs: &mut Regs, op: u32) {
    on_load(regs, op, cpu::load_thumb);
}

#[unsafe(link_section = ".itcm")]
#[unsafe(no_mangle)]
extern "C" fn on_arm_load(regs: &mut Regs, op: u32) {
    on_load(regs, op, cpu::load_arm);
}

#[inline(always)]
fn on_load(regs: &mut Regs, op: u32, load: impl Fn(&mut Regs, &mut CartridgeFirst, u32) -> bool) {
    measure!(enter(measure::Kind::Memory));
    let mut memory = CartridgeFirst { was_plain: true };
    if !load(regs, &mut memory, op) {
        return carry_out(regs, op);
    }
    // What comes from the card takes a while, during which something may have happened.
    if !memory.was_plain {
        irq::deliver(regs);
    }
    measure!(leave_or_report());
}

/// The game went on where it cannot run.
#[unsafe(link_section = ".itcm")]
#[unsafe(no_mangle)]
extern "C" fn on_fetch(regs: &mut Regs) {
    measure!(enter(measure::Kind::Jump));
    let at = regs.r[cpu::PC];
    match at >> 24 {
        // The cartridge is somewhere else.
        8..=0xD => far::enter(regs, at),
        // The small memory repeats.
        3 => regs.r[cpu::PC] = 0x0300_0000 | at & 0x7FFF,
        _ => match at {
            game::AFTER_INTERRUPT => irq::leave(regs),
            game::WAITING => calls::wait_on(regs),
            0 => game::reset(0),
            _ => crash::stop("The game got lost.", regs),
        },
    }
    irq::deliver(regs);
    measure!(leave_or_report());
}

/// The game called the BIOS.
#[unsafe(no_mangle)]
extern "C" fn on_call(regs: &mut Regs) {
    measure!(enter(measure::Kind::Bios));
    calls::call(regs);
    irq::deliver(regs);
    measure!(leave_or_report());
}

/// An instruction that does not exist: one of those that the loader has marked, or where the
/// copies of code end.
#[unsafe(link_section = ".itcm")]
#[unsafe(no_mangle)]
extern "C" fn on_undefined(regs: &mut Regs) {
    measure!(enter(measure::Kind::Marked));
    let is_thumb = regs.is_thumb();
    regs.r[cpu::PC] -= if is_thumb { 2 } else { 4 };
    if !far::go_on(regs) {
        // SAFETY: the processor has just read it.
        let op = unsafe { (regs.r[cpu::PC] as *const u32).read_volatile() };
        match patch::decode(op) {
            Some(op) if !is_thumb => game::carry_out(regs, op),
            _ => crash::stop("The game ran something that is not code.", regs),
        }
        regs.r[cpu::PC] += 4;
    }
    irq::deliver(regs);
    measure!(leave_or_report());
}

#[unsafe(link_section = ".itcm")]
#[unsafe(no_mangle)]
extern "C" fn on_interrupt(regs: &mut Regs) {
    measure!(enter(measure::Kind::Interrupt));
    irq::serve();
    irq::deliver(regs);
    measure!(leave());
}

#[unsafe(link_section = ".itcm")]
#[unsafe(no_mangle)]
extern "C" fn on_nested_interrupt() {
    #[cfg(feature = "measure")]
    measure::within(measure::Kind::Interrupt, irq::serve);
    #[cfg(not(feature = "measure"))]
    irq::serve();
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    trace!("@@ PANIC {info}");
    let line = info.location().map_or(0, |at| at.line());
    let mut regs = Regs::default();
    regs.r[0] = line;
    crash::stop("There is a mistake in this program.", &regs)
}
