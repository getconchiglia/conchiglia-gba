//! Everything in Conchiglia GBA that does not touch the console, so that it can be tested on a
//! computer.
#![cfg_attr(not(test), no_std)]

pub mod autoload;
pub mod bios;
pub mod cpu;
pub mod far;
pub mod fat;
pub mod fifo;
pub mod font;
pub mod ini;
pub mod ipc;
pub mod lcd;
pub mod patch;
pub mod psg;
pub mod rtc;
pub mod save;
pub mod timer;
pub mod view;
