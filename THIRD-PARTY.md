# Third-party components

The source code of Conchiglia GBA is licensed under the MIT License or the Apache License 2.0. The program also contains
parts of the components listed below, each under its own terms.

| Component | License |
| --- | --- |
| [calico](https://github.com/devkitPro/calico), system library, in the loader and in the program for the ARM7 | ZPL 2.1 |
| [newlib](https://sourceware.org/newlib/), the C library of devkitPro | BSD and similar |
| [libgcc](https://gcc.gnu.org/onlinedocs/gccint/Libgcc.html), support library of the compiler | GPL 3.0 with the GCC Runtime Library Exception |
| [Rust core library and compiler-builtins](https://github.com/rust-lang/rust) | MIT or Apache 2.0 |

The hypervisor itself, which runs beneath the game, only contains code of this project and of the Rust core library.

## Related projects

[GBARunner2](https://github.com/Gericom/GBARunner2) and [GBARunner3](https://github.com/Gericom/GBARunner3), by Gericom,
showed that GBA games can run in this way on the DS. They do not declare a license. This repository contains none of their
code.

[GBATEK](https://problemkaputt.de/gbatek.htm), by Martin Korth, documents the hardware of both consoles.
