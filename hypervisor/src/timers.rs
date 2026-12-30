//! The four timers, each on the one of the DS with the same number.

use crate::hardware::{self, read16, write16};
use crate::{Global, irq};
use gba_core::timer::{CASCADE, INTERRUPT, ON, Plan, period as cycles};

#[derive(Clone, Copy)]
struct Timer {
    start: u16,
    control: u16,
    plan: Plan,
    /// What it had counted when it was turned off.
    stopped: u16,
}

#[unsafe(link_section = ".dtcm")]
static TIMERS: Global<[Timer; 4]> = Global::new(
    [Timer {
        start: 0,
        control: 0,
        plan: Plan::NONE,
        stopped: 0,
    }; 4],
);

fn register(number: usize) -> usize {
    hardware::TIMERS + number * 4
}

/// `at` counts from the first register of the first timer.
pub fn read(at: usize) -> u16 {
    let number = at / 4;
    let timer = &TIMERS.get()[number];
    if at & 2 != 0 {
        timer.control
    } else if timer.control & ON == 0 {
        timer.stopped
    } else {
        timer.plan.read(read16(register(number)))
    }
}

pub fn write(at: usize, value: u16) {
    let number = at / 4;
    let timer = &mut TIMERS.get()[number];
    let was_on = timer.control & ON != 0;
    if at & 2 == 0 {
        timer.start = value;
        if !was_on {
            return;
        }
    } else {
        timer.control = value & (3 | CASCADE | INTERRUPT | ON);
        // The first has no other before it.
        if number == 0 {
            timer.control &= !CASCADE;
        }
    }
    #[cfg(feature = "measure")]
    if crate::measure::is_ours(number, timer.control & ON != 0) {
        irq::choose();
        return;
    }
    let register = register(number);
    if timer.control & ON == 0 {
        if was_on {
            timer.stopped = timer.plan.read(read16(register));
        }
        write16(register + 2, 0);
        irq::choose();
        return;
    }
    let plan = Plan::new(timer.start, timer.control);
    let keeps_pace = plan.divider == timer.plan.divider;
    timer.plan = plan;
    let control = timer.control & (CASCADE | INTERRUPT) | ON | plan.divider;
    if was_on && keeps_pace {
        // The new start counts from the next time around.
        write16(register, plan.start);
    } else {
        write16(register + 2, 0);
        write16(register, plan.start);
    }
    write16(register + 2, control);
    irq::choose();
}

/// Those of the console that have to interrupt.
pub fn interrupts() -> u32 {
    let mut lines = 0;
    for (i, timer) in TIMERS.get().iter().enumerate() {
        if timer.control & (ON | INTERRUPT) == ON | INTERRUPT {
            lines |= u32::from(irq::TIMER) << i;
        }
    }
    lines
}

/// How many cycles pass between two samples of a sound to which this timer gives the pace.
pub fn period(number: usize) -> Option<u32> {
    let timer = &TIMERS.get()[number];
    let is_plain = timer.control & (ON | CASCADE) == ON;
    is_plain.then(|| cycles(timer.start, timer.control))
}
