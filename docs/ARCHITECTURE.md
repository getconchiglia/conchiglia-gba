# Architecture

## Why the games are not emulated

The ARM9 of the DS executes all instructions of the ARM7 in the GBA, and is four times as fast, or eight times on the
DSi. Its two picture units descend from the one of the GBA. What differs is where things are: the cartridge, the registers
and part of the video memory of the GBA are at addresses that the DS uses for something else, or for nothing.

The hypervisor therefore lets the game run, in the mode of the processor with the fewest rights. The memory protection
unit refuses every access to a place that is not as on the GBA. The processor then stops at that instruction, the
hypervisor does what it would have done, and the game continues.

## Programs

| Program | Processor | Purpose |
| --- | --- | --- |
| Loader | ARM9 | Reads the settings, the game and the save, then hands over. It uses the system library, calico |
| Hypervisor | ARM9 | Runs beneath the game. It uses no library, and is a plain copy of memory inside the loader |
| Server | ARM7 | Sound, card, clock, some buttons and power. It starts with the loader and remains |

After the start, the two processors only communicate through a structure in main memory, defined in `core/src/ipc.rs`.
The ARM9 never waits for the sound: it writes orders in a queue, which the ARM7 carries out in an interrupt.

## Memory

Addresses are the same on both consoles. On the DS, the 4 MB of memory repeat, and the upper addresses are the last part
of them.

| Address | Contents |
| --- | --- |
| `0x02000000` | Work memory of the GBA, 256 KB, where it has always been |
| `0x02040000` | The game: up to 3 MB on the DS, and 15 MB on the DSi |
| `0x02F40000` | Hypervisor |
| `0x02F78000` | What the two processors tell each other |
| `0x02F80000` | Save, 128 KB |
| `0x02FA0000` | More room for pieces of the game |
| `0x02FCC000` | System library on the ARM7 |
| `0x03000000` | Small work memory of the GBA, 32 KB, in the shared memory of the DS |
| `0x01FF8000` | Fast code of the hypervisor. This memory repeats from address 0, where the processor looks for the vectors |
| `0x02FF0000` | Fast data and stacks of the hypervisor |

### Caches

Everything that is cached is also written to memory at once, so data never has to be written back. The hypervisor forgets
the cached instructions after each copy to work memory and before each interruption of the game, since code for the GBA
does not know that there is a cache.

## Cartridge

The code of the game executes where the loader has put it, `0x02040000`, and not at `0x08000000`. A jump to the original
address is refused, and the hypervisor moves the program counter. From then on, relative jumps and constants near the code
need no help. Data that the game reaches with an absolute address is read by the hypervisor each time.

A game that does not fit keeps its first 2 MB in memory, or 12 MB on the DSi. The rest is divided into pieces of 8 KB,
which are read from the card when needed. The pieces used least recently give way. While a piece is read, sound and picture
continue.

### Code outside the part in memory

Pieces come and go, so that no code can run from them: a function may return to any place where it has been called. Code
of the rest runs from copies of 32 KB, which are loaded when the game first goes there and then remain. A copy lies at
another distance from everything else than on the cartridge, and must not leave its limits unnoticed. `core/src/far.rs`
prepares it:

- Calls that lead out of the copy, and long jumps, are replaced with instructions that do not exist and that contain the
  distance. When the processor stops at one, the hypervisor finds or loads the other side, and writes a direct call.
- The copy lies between two margins of 4 KB, as far as other instructions reach. They contain instructions that do not
  exist, where the game goes on in the next copy, and the constants that the code reads there.
- For a `switch`, compilers call a function that reads a table after the call. The hypervisor carries it out itself, since
  the table and the cases may be in another copy.

Constants among the code may look like calls. What the code before them reads, and what cannot be reached by running past
the previous instruction, tells them apart.

On the DSi there is room for 71 copies, and on the DS for 20. The pieces have what remains.

### Marked instructions

Two instructions behave differently without stopping the processor: those that read and write its mode. The loader replaces
them with instructions that do not exist. To avoid changing pictures or sounds that happen to look the same, it only
replaces them when they are surrounded by other instructions.

## Processor

- **Modes.** The game believes that it changes mode. The hypervisor keeps the registers of each mode.
- **Interruptions.** They are delivered when the game allows them, in the way of the BIOS, through the address at
  `0x03007FFC`.
- **BIOS.** Its functions are implemented in `core/src/bios.rs` and `hypervisor/src/calls.rs`.
- **Long work.** While memory is copied or unpacked for the game, the hypervisor still answers the interruptions of the
  console, so that the picture and the sound go on. The game gets its own afterwards.
- **Refused accesses.** `core/src/cpu.rs` carries out all instructions that read and write memory, with the behavior of
  the ARM7 at odd addresses.
- **Nothing.** Where the GBA has no memory, the instruction that the processor has read last is still on the wires. Some
  games look for a list at an address that they do not have, and only find its end because of that, so
  `hypervisor/src/memory.rs` answers with the same instruction.

## Picture

The first picture unit draws the picture of the GBA in its top left corner. A capture writes it to memory at the same
time, and the second unit shows it one frame later, enlarged to the whole screen or in the middle of it.

- The visible lines of the DS match those of the GBA, which allows effects at each line. The 68 lines that follow are
  stretched over 103. A frame lasts 0.3% less than on the GBA.
- Modes 0, 1 and 2 are drawn directly from the memory in which the game writes.
- In mode 4, the lines are 240 points long, which the DS cannot represent. The layer is slanted by one row for each 256
  points, which has the same result. When the game turns the layer, and in modes 3 and 5, the picture is copied once for
  each frame.
- The second unit enlarges the picture while it draws, which takes no time from the game. Across, 17 points show 16, and
  down, 8 lines show 7: the result is 254 by 183 points, out of 256 by 192. Points are repeated and never mixed, since the
  hardware cannot do otherwise.
- Pictures alternate between two banks of memory, one of which can only be shown as a layer, and the other only as
  sprites. Both must repeat the same points, or the picture would tremble. `core/src/view.rs` contains the arrangement of
  the sprites that makes this possible, and its tests compare the two at each point.
- Either unit can have either screen. The ARM7 sees X and Y, and controls the lights, so it decides where the game is and
  tells the hypervisor, which exchanges the two units between two pictures.

## Sound

Recorded sounds go through two queues on the GBA, which a copy channel fills. The hypervisor copies the samples ahead of
time into a ring for each queue, every eight lines, and the ARM7 plays the rings. Each one uses two channels of the DS, one
for each side. The other four voices are computed 256 times in a second, and use the channels of the DS with the same
function.

## Saves

The type is recognized from the text that the libraries of the time leave in each game. The ARM9 changes the save in
memory and marks each changed part of 512 bytes. The ARM7 writes the marked parts when nothing has changed for a third of a
second, or after five seconds in any case. When the user leaves, all that remains is written first.

The file has the length of the memory in the cartridge. New files are filled with `0xFF`. The position of both files on the
card is determined before the game starts, so no other part of the card is written later.

## Starting from a launcher

There are two ways:

1. Write `/_nds/conchiglia-gba.ini`, as described in the [README](../README.md#usage), and start `conchiglia-gba.nds`. On
   the DSi, this works with the automatic start of Unlaunch, which cannot pass arguments.
2. Pass the path of the game as the first argument after the name of the program. The other settings are read from the
   file, except `SAV_PATH`, which belongs to another game.

`QUIT_PATH` is the program to return to. The path is given to Unlaunch when the console restarts.

## Limits

Not implemented:

- link cable, wireless adapter, and cartridges with other sensors or with a motor;
- more code outside the part in memory than there is room for, as described [above](#code-outside-the-part-in-memory);
- writes of a single byte to the palette and to the video memory, which the DS ignores;
- repetitions of the 256 KB of work memory, for games that write beyond its end;
- effects within a line;
- the exact number of cycles of each instruction.

## The 3DS

There is no version for the 3DS, because it would serve no purpose. That console contains the hardware of the GBA, and
[open_agb_firm](https://github.com/profi200/open_agb_firm) and the titles for its Virtual Console use it without any of
these limits. Conchiglia 3DS relies on them.
