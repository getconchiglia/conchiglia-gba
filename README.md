# Conchiglia GBA

Conchiglia GBA runs Game Boy Advance games on the Nintendo DS and DSi. The games are not emulated: the processor of the
console executes them directly, and a small hypervisor takes the place of the hardware that the DS does not have. It is
written in Rust.

It has no menu. It reads which game to start from a settings file, or receives it from a launcher, and gets out of the
way. It is part of the Conchiglia projects, and can be used without them:

| Project | Description |
| --- | --- |
| **Conchiglia GBA** | Hypervisor for GBA games on the DS and DSi |
| [Conchiglia DSi](https://github.com/getconchiglia/conchiglia-dsi) | Game launcher for the DSi |
| [Conchiglia 3DS](https://github.com/getconchiglia/conchiglia-3ds) | Game launcher for the 3DS |
| [Conchiglia](https://github.com/getconchiglia/conchiglia) | Library manager for Windows, macOS and Linux |
| [Conchiglia Cloud](https://github.com/getconchiglia/conchiglia-cloud) | Self-hosted save synchronization server |

## Purpose

Conchiglia GBA is a free and open source project for people who want to preserve the games they own, in the same way that
others digitize their records and discs. The DSi has no slot for GBA cartridges, but its processor can still run their
code.

## Features

- Single file, `conchiglia-gba.nds`, which contains everything. No BIOS image is needed: its functions are written anew.
- All six video modes of the GBA, enlarged to the whole screen or at the original size, on the top or on the bottom
  screen.
- Recorded sound and the four voices inherited from the Game Boy.
- Saves of every type (SRAM, Flash, EEPROM), in a `.sav` file next to the game, in the raw format that other programs use.
- Real-time clock, for the games whose cartridge has one.
- Games of up to 32 MB. What does not fit in memory is read from the card while the game runs.
- Return to the launcher after each game on the DSi.

## Compatibility

On a DSi, an earlier build has run the test game, which passed all of its checks, and two commercial games have been played.
Nothing has been verified on a DS yet. The following table indicates what has been verified on a console, and what has
only been covered by automated tests on a computer, with games written for this purpose.

| Feature | Verified in tests | Verified on a console |
| --- | --- | --- |
| Processor, memory, copies, timers, interruptions | Yes | On a DSi, with the test game |
| Video modes, sprites, windows, effects at each line | Yes | Not yet |
| Choice of the screen during a game | In part | On a DSi |
| Sound | Yes | Not yet |
| Saves, written to the card and read again | Yes | Not yet |
| Games longer than the memory | Yes | Not yet |
| Real-time clock | In part | Not yet |
| Speed | No | Not yet |
| SD card of the DSi, and return to the launcher | No | Not yet |

The [architecture](docs/ARCHITECTURE.md#limits) lists what is known not to work, such as the link cable. Reports are
welcome in the [issue tracker](https://github.com/getconchiglia/conchiglia-gba/issues). Until the features that you use
are verified, keep a copy of your saves.

## Requirements

- A Nintendo DSi or DSi XL with [Unlaunch](https://problemkaputt.de/unlaunch.htm) 2.0 or later, or a Nintendo DS or
  DS Lite with a flashcard that supports DLDI.
- A card formatted as FAT16 or FAT32, with games in `.gba` format.

## Installation

1. Download `conchiglia-gba.nds` from the
   [latest release](https://github.com/getconchiglia/conchiglia-gba/releases/latest). `SHA256SUMS` contains its checksum.
2. Copy it to the card, in any folder.
3. In the folder `_nds` of the card, which can be created if it does not exist, create a text file named
   `conchiglia-gba.ini` with the path of the game:

   ```ini
   [CONCHIGLIA-GBA]
   GBA_PATH = sd:/games/game.gba
   ```

4. Start `conchiglia-gba.nds` with Unlaunch, or with the menu of the flashcard.

The program does not write anything to the internal memory of the console.

## Usage

In a game, hold **L + R + Down + B** for two seconds to leave. On the DSi, the launcher opens again, or the menu of
Unlaunch if there is none. On the DS, the console turns off. In both cases, the save is written before.

These buttons change the picture at any time. The game does not notice them:

| Buttons | Function |
| --- | --- |
| **X + Down** | Moves the game to the lower screen |
| **X + Up** | Moves the game back to the upper screen, where it starts |
| **Y + Left** | Enlarges the picture to the whole screen, or shows it at its original size, with a border |

The other screen is off.

These are the settings of the file. Only the first one is required:

| Setting | Value |
| --- | --- |
| `GBA_PATH` | The game to start |
| `SAV_PATH` | Its save. Without this setting, it is the file next to the game, with the extension `.sav` |
| `QUIT_PATH` | The program to start when the game ends, on the DSi |
| `SCREEN` | `top`, as without this setting, or `bottom`: where games start. **X + Up** and **X + Down** change it during the game |
| `SIZE` | `full`, as without this setting, or `original`. **Y + Left** changes it during the game |
| `LIGHTER` | From `0`, as without this setting, to `3`: how much lighter the picture is than the game wants |
| `SAVE_TYPE` | `SRAM`, `FLASH64`, `FLASH128`, `EEPROM512` or `EEPROM8K`, for the few games in which it is not recognized |
| `RTC` | `1` or `0`, to add or to remove the clock |

A launcher that can pass arguments to a program can pass the path of the game instead, which has precedence over the
file. The [architecture](docs/ARCHITECTURE.md#starting-from-a-launcher) describes both ways.

## Development

### Prerequisites

- [rustup](https://rustup.rs). The toolchain specified in `rust-toolchain.toml` is installed automatically.
- [devkitPro](https://devkitpro.org/wiki/Getting_Started) with the `nds-dev` package group.
- Python 3.
- Optionally, [melonDS](https://melonds.kuribo64.net) 1.1 and [Pillow](https://python-pillow.org), to verify the picture
  and the sound.

### Building

```sh
git clone https://github.com/getconchiglia/conchiglia-gba.git
cd conchiglia-gba
./build.sh
```

The build produces `build/conchiglia-gba.nds`.

### Testing

Run the following checks before submitting a change:

```sh
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
cargo test
./build.sh trace
tests/games.sh
tests/simulator.sh
```

The last three commands build the program with a log, build the test games, and run them in a simulator of the processor
of the DS. [Testing](docs/TESTING.md) describes them, how to use the emulator, and what to verify on a console.

### Repository layout

| Path | Contents |
| --- | --- |
| `core` | Everything that does not need the console, with its tests |
| `loader` | The program that starts first, and brings the game into memory |
| `hypervisor` | What runs beneath the game, on the main processor |
| `arm7` | What runs on the second processor: sound, card, clock and power |
| `games` | Small GBA games that check the hypervisor from the inside |
| `simulator` | A model of the processor of the DS, which runs the hypervisor on a computer |
| `tests` | Scripts that run the games |

### Releasing

1. Update the version in `Cargo.toml`.
2. Push a tag with the same version, such as `v1.0.0`.
3. Review and publish the draft release created by the [release workflow](.github/workflows/release.yml).

When started manually, the workflow builds the program without creating a release.

## Use of artificial intelligence

Generative AI tools are used extensively in the development of this project, including its code, tests,
documentation and graphics. The software is provided as is, without warranty of any kind. Keep a backup of the card and
of your saves.

## Legal notice

Conchiglia GBA is an independent project, not affiliated with, endorsed by or sponsored by any console manufacturer or
game publisher. Product names are used solely to describe compatibility and are the property of their respective owners.

This project does not contain or distribute games or system software. Use it only with copies of games that you own, in
accordance with the laws of your country.

## License

Licensed under either the [MIT License](LICENSE-MIT) or the [Apache License 2.0](LICENSE-APACHE), at your option.
[THIRD-PARTY.md](THIRD-PARTY.md) lists the libraries of the system that the program contains.
