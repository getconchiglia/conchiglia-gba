//! What starts first: finds the game and its save, puts them in memory, and hands over.
//!
//! There is nothing to choose here. The launcher writes what to play into
//! `/_nds/conchiglia-gba.ini`, or passes the path of the game as an argument.

#![no_std]

mod card;
mod ffi;

mod screen;

use card::Card;
use core::ffi::{CStr, c_char};
use core::fmt::Write;
use core::ptr::{addr_of, addr_of_mut, read_volatile, write_volatile};
use core::slice::from_raw_parts_mut;
use gba_core::fat::{self, Volume};
use gba_core::ipc::{self, Boot, From7, From9, Run, SECTOR, Shared};
use gba_core::{autoload, ini, patch, save};
use screen::Screen;

const SETTINGS: &str = "/_nds/conchiglia-gba.ini";
/// The hypervisor, as `build.sh` has made it.
static HYPERVISOR: &[u8] = include_bytes!(env!("HYPERVISOR"));

/// The clock of a few cartridges.
const CLOCK: &[u8] = b"SIIRTC_V";
/// The longest game that a cartridge can hold.
const ROM_MAX: u32 = 32 * 1024 * 1024;
/// What is before the first instruction.
const HEADER: u32 = 0xC0;
/// How much is read at once, so that the bar moves.
const STEP: usize = 64 * 1024;

/// A sentence for the player.
enum Failure {
    Text(&'static str),
    Card(&'static str, fat::Error),
}

type Result<T> = core::result::Result<T, Failure>;

trait Explain<T> {
    fn explain(self, what: &'static str) -> Result<T>;
}

impl<T> Explain<T> for fat::Result<T> {
    fn explain(self, what: &'static str) -> Result<T> {
        self.map_err(|error| Failure::Card(what, error))
    }
}

fn reason(error: fat::Error) -> &'static str {
    match error {
        fat::Error::Card => "The card does not answer.",
        fat::Error::Format => "The card is not FAT16 or FAT32.",
        fat::Error::ExFat => "The card is exFAT. It has to be FAT32.",
        fat::Error::NotFound => "It is not on the card.",
        fat::Error::Fragmented => "It is in too many pieces. Copy it to the card again.",
        fat::Error::Full => "The card is full.",
        fat::Error::Damaged => "The card is damaged. Check it on a computer.",
    }
}

/// Text of a limited length.
struct Text<const N: usize> {
    bytes: [u8; N],
    len: usize,
}

impl<const N: usize> Text<N> {
    const fn new() -> Self {
        Self {
            bytes: [0; N],
            len: 0,
        }
    }
    fn get(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.len]).unwrap_or("")
    }
}

impl<const N: usize> Write for Text<N> {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        let to = self.bytes.get_mut(self.len..self.len + text.len());
        to.ok_or(core::fmt::Error)?.copy_from_slice(text.as_bytes());
        self.len += text.len();
        Ok(())
    }
}

/// With 4 MB, the system library only lets us use the first of the places where the memory
/// repeats.
fn here(at: usize) -> usize {
    if ffi::is_dsi() { at } else { at & 0x023F_FFFF }
}

fn shared() -> *mut Shared {
    here(ipc::SHARED) as *mut Shared
}

/// Memory that nobody else uses yet.
fn memory(at: usize, len: usize) -> &'static mut [u8] {
    // SAFETY: only for the places in `ipc`, which are apart from each other and from this
    // program. Each caller is done with the slice before the next one takes it.
    unsafe { from_raw_parts_mut(here(at) as *mut u8, len) }
}

#[unsafe(no_mangle)]
extern "C" fn main(argc: i32, argv: *const *const c_char) -> i32 {
    ffi::log("start");
    // SAFETY: waits for the servers on the ARM7.
    unsafe {
        ffi::tickInit();
        ffi::blkInit();
        ffi::pxiWaitRemote(ffi::CHANNEL);
    }
    let mut argument = Text::<256>::new();
    if argc > 1 {
        // SAFETY: the system library passes that many texts. This one is copied, since it may
        // be where the game goes.
        let text = unsafe { CStr::from_ptr(*argv.add(1)) };
        let _ = argument.write_str(text.to_str().unwrap_or(""));
    }
    ffi::log("the ARM7 is there");
    let mut screen = Screen::new();
    let mut quit = None;
    let failure = match prepare(argument.get(), &mut screen, &mut quit) {
        Ok(()) => ffi::hand_over(here(ipc::HYPERVISOR)),
        Err(failure) => failure,
    };
    screen.clear();
    match failure {
        Failure::Text(text) => screen.write(text),
        Failure::Card(what, error) => {
            screen.write(what);
            screen.line();
            screen.write(reason(error));
        }
    }
    screen.line();
    screen.line();
    screen.write("Press any button to leave.");
    #[cfg(feature = "trace")]
    {
        screen.print(100);
        ffi::log("END");
    }
    ffi::wait_for_button();
    if let Some(block) = quit.filter(|_| ffi::is_dsi()) {
        memory(autoload::AT, autoload::LEN).copy_from_slice(&block);
        ffi::flush();
    }
    0
}

fn prepare(
    argument: &str,
    screen: &mut Screen,
    quit: &mut Option<[u8; autoload::LEN]>,
) -> Result<()> {
    let card = Card::open().ok_or(Failure::Text("There is no card."))?;
    let device = card.device;
    let mut volume = Volume::mount(card).explain("The card cannot be read.")?;

    let mut settings = [0; 4096];
    let len = match volume.find(SETTINGS) {
        Ok(file) => volume
            .read(&file, &mut settings)
            .explain("The settings cannot be read.")?,
        Err(_) => 0,
    };
    let settings = core::str::from_utf8(&settings[..len])
        .map_err(|_| Failure::Text("The settings are not text in UTF-8."))?;
    let setting = |name| ini::get(settings, name);
    let is_on = |name, default| setting(name).map_or(default, |value| value != "0");
    let is_bottom = setting("SCREEN").is_some_and(|value| value.eq_ignore_ascii_case("bottom"));
    screen.choose(is_bottom);
    *quit = setting("QUIT_PATH").and_then(|path| autoload::block(ini::on_card(path)));

    let path = Some(argument)
        .filter(|path| !path.is_empty())
        .or(setting("GBA_PATH"))
        .map(ini::on_card)
        .ok_or(Failure::Text(
            "There is no game to start. Write GBA_PATH in /_nds/conchiglia-gba.ini.",
        ))?;
    let mut beside = Text::<260>::new();
    let save_path = match setting("SAV_PATH").filter(|_| argument.is_empty()) {
        Some(path) => ini::on_card(path),
        None => {
            let stem = path.rsplit_once('.').map_or(path, |(stem, _)| stem);
            let _ = write!(beside, "{stem}.sav");
            beside.get()
        }
    };

    // Everything here is zero from now on.
    memory(ipc::SHARED, size_of::<Shared>()).fill(0);
    // SAFETY: all its fields are numbers, for which zero is a value. The ARM7 waits, and does
    // not look at it yet.
    let boot: &mut Boot = unsafe { &mut (*shared()).boot };

    let rom = volume.find(path).explain("The game cannot be opened.")?;
    if rom.is_folder || rom.len <= HEADER {
        return Err(Failure::Text("This is not a GBA game."));
    }
    let rom_len = rom.len.min(ROM_MAX);
    let (room, keep) = if ffi::is_dsi() {
        (ipc::ROM_ROOM_DSI, ipc::ROM_KEEP_DSI)
    } else {
        (ipc::ROM_ROOM_DS, ipc::ROM_KEEP_DS)
    };
    boot.rom_len = rom_len;
    boot.rom_here = if rom_len > room as u32 {
        keep as u32
    } else {
        rom_len
    };
    boot.device = device;
    boot.screen = is_bottom.into();
    let is_small = |value: &str| value.eq_ignore_ascii_case("original");
    boot.is_small = setting("SIZE").is_some_and(is_small).into();
    let lighter = setting("LIGHTER").and_then(|value| value.parse().ok());
    boot.lighter = lighter.unwrap_or(0).min(ipc::LIGHTER_MAX);
    boot.is_dsi = ffi::is_dsi().into();
    let count = volume.runs(&rom, &mut boot.rom_runs);
    boot.rom_run_count = count.explain("The game cannot be read.")? as u32;
    let runs = &boot.rom_runs[..boot.rom_run_count as usize];

    screen.clear();
    screen.write(path.rsplit('/').next().unwrap_or(path));
    screen.line();
    screen.line();
    screen.write("Loading the game");
    screen.progress(0, 1);
    let loaded = memory(ipc::ROM, (boot.rom_here as usize).next_multiple_of(SECTOR));
    let mut done = 0;
    for piece in loaded.chunks_mut(STEP) {
        volume
            .disk()
            .read_file(runs, done as u32, piece)
            .explain("The game cannot be read.")?;
        done += piece.len();
        screen.progress(done, boot.rom_here as usize);
    }

    #[cfg(feature = "trace")]
    if setting("PRINT").is_some() {
        screen.print(101);
    }
    let mut marks = Marks::default();
    marks.search(loaded);
    // Most games have the marks near their beginning. Otherwise the rest is read once.
    let kind = setting("SAVE_TYPE").and_then(save::named);
    if kind.is_none() && marks.kind.is_none() && rom_len > boot.rom_here {
        screen.clear();
        screen.write("Looking for the kind of save");
        let buffer = memory(ipc::SPARE, STEP * 2);
        let total = (rom_len - boot.rom_here) as usize;
        let mut done = 0;
        while done < total && marks.kind.is_none() {
            let len = STEP.min((total - done).next_multiple_of(SECTOR));
            let sector = (boot.rom_here as usize + done) / SECTOR;
            volume
                .disk()
                .read_file(runs, (sector * SECTOR) as u32, &mut buffer[..len])
                .explain("The game cannot be read.")?;
            marks.search(&buffer[..len]);
            done += len;
            screen.progress(done, total);
        }
    }
    let (kind, len) = kind.or(marks.kind).unwrap_or(save::UNKNOWN);
    boot.has_clock = u32::from(is_on("RTC", marks.has_clock));

    screen.clear();
    screen.write("Opening the save");
    let file = volume
        .lengthen(save_path, len)
        .explain("The save cannot be opened.")?;
    let count = volume.runs(&file, &mut boot.save_runs);
    boot.save_run_count = count.explain("The save cannot be opened.")? as u32;
    boot.save_kind = kind as u32;
    boot.save_len = len;
    let runs: &[Run] = &boot.save_runs[..boot.save_run_count as usize];
    let content = memory(ipc::SAVE, len as usize);
    volume
        .disk()
        .read_file(runs, 0, content)
        .explain("The save cannot be read.")?;

    #[cfg(feature = "measure")]
    {
        // A file for each game, with the letters that its cartridge has as a name.
        let letter = |i: usize| match loaded[0xAC + i] {
            byte if byte.is_ascii_alphanumeric() => char::from(byte),
            _ => '_',
        };
        let [a, b, c, d] = core::array::from_fn(letter);
        // Another one each time, so that those before stay.
        let mut path = Text::<64>::new();
        for number in 1..100 {
            path = Text::new();
            let _ = write!(path, "/_nds/conchiglia-gba-{a}{b}{c}{d}-{number}.txt");
            if volume.find(path.get()).is_err() {
                break;
            }
        }
        let file = volume
            .lengthen(path.get(), ipc::REPORT_LEN as u32)
            .explain("The report cannot be created.")?;
        let count = volume.runs(&file, &mut boot.report_runs);
        boot.report_run_count = count.explain("The report cannot be created.")? as u32;
    }

    if let Some(block) = quit {
        boot.quit = *block;
        boot.has_quit = 1;
    }
    let (_, words, _) = {
        // SAFETY: any bytes are numbers of 32 bits, and the game begins at a multiple of 4.
        unsafe { loaded.align_to_mut::<u32>() }
    };
    patch::mark(words);
    memory(ipc::HYPERVISOR, HYPERVISOR.len()).copy_from_slice(HYPERVISOR);
    start_server()
}

/// The ARM7 begins to look at the shared memory.
fn start_server() -> Result<()> {
    ffi::log("ready");
    ffi::flush();
    ffi::send(ffi::CHANNEL);
    // SAFETY: a word that the ARM7 writes, read without what the cache remembers.
    let is_ready = || unsafe {
        let from7: *const From7 = addr_of!((*shared()).from7);
        ffi::forget(from7.cast(), size_of::<From7>());
        read_volatile(addr_of!((*from7).is_ready)) != 0
    };
    for _ in 0..120 {
        if is_ready() {
            // SAFETY: the counters begin at zero, as they were left above.
            unsafe {
                let from9: *mut From9 = addr_of_mut!((*shared()).from9);
                write_volatile(addr_of_mut!((*from9).leave), 0);
            }
            return Ok(());
        }
        ffi::wait_for_frame();
    }
    Err(Failure::Text("The other processor does not answer."))
}

#[derive(Default)]
struct Marks {
    kind: Option<(save::Kind, u32)>,
    has_clock: bool,
}

impl Marks {
    fn search(&mut self, bytes: &[u8]) {
        self.kind = self.kind.or_else(|| save::detect(bytes));
        let first = u32::from_le_bytes([CLOCK[0], CLOCK[1], CLOCK[2], CLOCK[3]]);
        let (words, _) = bytes.as_chunks::<4>();
        self.has_clock |= words.iter().enumerate().any(|(i, word)| {
            u32::from_le_bytes(*word) == first && bytes[i * 4..].starts_with(CLOCK)
        });
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    let mut screen = Screen::new();
    let mut text = Text::<256>::new();
    let _ = write!(text, "{info}");
    screen.write("Something went wrong in this program.");
    screen.line();
    screen.write(text.get());
    loop {
        ffi::wait_for_frame();
    }
}
