# Testing

Work is verified at four levels. Each one covers what the previous ones cannot.

## Tests on the computer

```sh
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
cargo test
```

`core` contains everything that does not depend on the console: decoding of instructions, functions of the BIOS, file
system, saves, voices, arithmetic of the picture. On macOS, the tests of the file system are also checked with
`fsck_msdos`.

## Simulator

```sh
./build.sh trace
tests/games.sh
tests/simulator.sh
```

The first command builds the program with a log, the second builds the games in `games`, and the third runs each of them in
the hypervisor, with the memory of a DS and with that of a DSi. The simulator in `simulator` executes the same binary that
runs on the console, on a model of the ARM946E-S with memory protection and caches. It reports:

- every check that the games fail;
- every value that a cache returns after it has changed in memory, which on a console would be an error that comes and
  goes;
- a game that crashes, or that does not end;
- whether the buttons that leave a game and those that change the size and the screen have their effect.

The game `far` contains three copies of 1200 functions that `games/far.py` writes at random, one of them in the part that
is always in memory and two outside it, and compares their results.

It has no picture and no sound, replaces the ARM7, and does not measure speed. `--picture FILE` keeps the screen that
follows a crash.

## Emulator

```sh
tests/melonds.sh
```

The command uses [melonDS](https://melonds.kuribo64.net) 1.1 in DS mode, with settings and a card of its own in
`build/emulator`. The expected path is that of macOS, and the variable `MELONDS` changes it. It verifies:

- the pictures of the games, compared with the checksums in `tests/pictures.txt`. They are saved in
  `build/emulator/pictures.png`. After an intended change, look at them, and then add `--update` to the command in the
  script;
- the whole screen in both sizes, which has to be the same as a layer and as sprites. No emulator tells what the second
  unit shows, so that the first one draws it again with the same registers;
- the pitch and the volume of the sounds, which the console itself records;
- the saves, in a second start with the same card.

`tests/emulator.sh GAME.gba` runs any game and shows its log.

melonDS 1.1 does not restore the register with the address when the processor stops at a refused access. Most games, which
rely on it all the time, therefore do not run in the emulator. The games in `games` avoid those instructions, except
`forms`, `program` and `far`, which are only for the simulator and for the console. melonDS does not emulate the caches
either.

## Console

The following can only be verified on a console:

- [ ] A game starts from the SD card of a DSi, and from a flashcard on a DS.
- [ ] `conchiglia-test.gba` ends with a green screen: see below.
- [ ] Sound without interruptions for ten minutes.
- [ ] Speed: a game that is always smooth on a GBA remains so.
- [ ] A save is still there after leaving with the buttons, after turning the console off, and after closing it.
- [ ] Return to the launcher on the DSi.
- [ ] A game longer than 15 MB on the DSi, and longer than 3 MB on the DS, also with code at its end.
- [ ] Closing and opening the console during a game.
- [ ] The picture fills the screen and does not tremble. Look at thin lines and at text in a game that stands still.
  Y and Left show it at the original size and back.
- [ ] The Legend of Zelda: The Minish Cap goes on after the film at the beginning of a new game.
- [ ] X and Down move the game to the lower screen, X and Up back to the upper one, and the other one is off. The game
  does not notice. After closing and opening the console, the same screen is on. With `SCREEN = bottom`, the game starts
  on the lower one.

### Measuring

```sh
tests/card.sh
```

The command creates `build/card`, whose content is copied to the root of a card, and the same as
`build/conchiglia-gba-test.zip`:

- `conchiglia-gba.nds`, the program for everybody;
- `conchiglia-gba-measure.nds`, the same with the feature `measure`;
- `conchiglia-test.gba`, a game that runs all checks, measures how long things take, and shows the pictures and plays the
  sounds that `tests/melonds.sh` verifies. It takes about half a minute. The screen is green at the end if every check was
  right, and red otherwise;
- `_nds/conchiglia-gba.ini`, which starts that game.

`conchiglia-gba-measure.nds` writes to the card where the time goes, in `/_nds/conchiglia-gba-CODE-N.txt`. `CODE` is the
code of the game, and `N` is another number for each start. The file is written after two seconds, then every ten
seconds, and also when the game is left with the buttons and when it crashes. It contains no part of the save.

| In the report | Meaning |
| --- | --- |
| `without rest` | Pictures during which the game never waited. In a game that waits for the next picture, as most do, these are the ones that came late |
| `share`, `busy` | Of the whole time, and only of the time during pictures without rest |
| `late by` | How many lines after its time the hypervisor has done something for the picture or the sound |
| `to measure takes` | Cycles of the processor, at 67 MHz, that each stop takes because it is measured |
| `game` | The game itself |
| `memory` | Accesses to registers, to the cartridge, and to other memory that the game does not reach alone |
| `jumps` | Jumps to the cartridge, and the ends of interruptions |
| `bios`, `marked` | Functions of the BIOS, and instructions that have been replaced |
| `code from the rest` | How many copies of 32 KB contain code from outside the part in memory |
| `interr`, `card` | Interruptions of the console, and waiting for the card |
| `rest` | The game waits |
| `speed` | Only from `conchiglia-test.gba`: cycles of the GBA, at 16.78 MHz, for each operation |

The measuring itself takes time, so that games are somewhat slower than with `conchiglia-gba.nds`. It needs a timer that
the game does not use. Without one, the report has no times.
