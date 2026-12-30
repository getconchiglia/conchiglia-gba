//! Small games of the GBA that check the hypervisor from the inside. They know nothing of it:
//! they also run on a GBA, and in emulators, which print what they say.

#![no_std]

mod checks;
mod forms;
mod gba;
mod long;
mod pictures;
mod saves;
mod sound;
mod speed;
mod start;

use gba::say;

#[unsafe(no_mangle)]
extern "C" fn main() -> ! {
    gba::open_log();
    say!("@@ HELLO");
    gba::enable_interrupts();
    if cfg!(feature = "console") {
        // All that makes sense on a console, one after the other.
        forms::run();
        checks::run();
        speed::run();
        pictures::run();
        sound::run();
    } else if cfg!(feature = "speed") {
        speed::run();
    } else if cfg!(feature = "forms") {
        forms::run();
    } else if cfg!(feature = "long") {
        long::run();
    } else if cfg!(feature = "lost") {
        // Where nothing is.
        gba::jump(0x0500_0000);
    } else if cfg!(feature = "leave") {
        saves::leave();
    } else if cfg!(any(feature = "sram", feature = "flash", feature = "eeprom")) {
        saves::run();
    } else {
        checks::run();
        pictures::run();
        sound::run();
        // Nothing can be shown after this.
        pictures::sizes();
    }
    if cfg!(feature = "console") {
        gba::show_result();
        gba::keep_picture(11);
    }
    say!("@@ END");
    loop {
        gba::wait_for_frame();
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    say!("@@ FAIL {info}");
    say!("@@ END");
    loop {}
}
