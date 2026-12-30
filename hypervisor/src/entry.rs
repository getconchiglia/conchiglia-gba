//! What happens before the first line of Rust, and where the processor goes when the game does
//! something that it may not do.

use core::arch::global_asm;
use gba_core::cpu::Regs;

/// The registers of the game, whenever it does not run.
#[unsafe(link_section = ".dtcm")]
#[unsafe(no_mangle)]
pub static mut GAME: Regs = Regs {
    r: [0; 16],
    cpsr: 0,
};

/// The parts into which the memory is divided, and what each allows. The higher the number, the
/// more it counts. The game runs with fewer rights than this program.
///
/// Everything that is cached is also written at once to memory, since the instructions have a
/// cache of their own, which would not notice.
mod regions {
    const fn region(at: u32, len: u32) -> u32 {
        at | (len.trailing_zeros() - 1) << 1 | 1
    }
    const KB: u32 = 1024;
    pub const ALL: u32 = 0x3F;
    /// The main memory: the game reads it, since a part of it is the cartridge.
    pub const MAIN: u32 = region(0x0200_0000, 16 * 1024 * KB);
    pub const EWRAM: u32 = region(0x0200_0000, 256 * KB);
    pub const IWRAM: u32 = region(0x0300_0000, 32 * KB);
    /// Games copy short routines to the stack, and run them there.
    pub const STACK: u32 = region(0x0300_7000, 4 * KB);
    pub const OAM: u32 = region(0x0700_0000, 4 * KB);
    pub const VRAM: u32 = region(0x0600_0000, 64 * KB);

    /// For these, a bit for each region.
    pub const CACHED_DATA: u32 = 0b0001_1110;
    pub const CACHED_CODE: u32 = 0b0000_1110;
    pub const BUFFERED: u32 = 0b1110_0000;
    /// For these, four bits for each: 1 is only for this program, 2 lets the game read, 3 also
    /// write, and 6 lets everybody run what is there.
    pub const DATA: u32 = 0x3333_3321;
    pub const CODE: u32 = 0x1116_6661;
}

/// The last region changes: see [`crate::video`].
pub const PALETTE: u32 = 0x0500_0000 | 11 << 1 | 1;
pub const MORE_VRAM: u32 = 0x0601_0000 | 13 << 1 | 1;

/// Sets what the last region is.
pub fn set_last_region(region: u32) {
    // SAFETY: both of its values only give the game access to the video memory.
    unsafe {
        core::arch::asm!("mcr p15, 0, {}, c6, c7, 0", in(reg) region, options(nostack));
    }
}

global_asm!(
    r#"
    .section .start, "ax"
    .arm
    .global _start
_start:
    msr cpsr_c, #0xD3
    ldr r0, =0x00002078
    mcr p15, 0, r0, c1, c0, 0

    @ The two small and fast memories.
    ldr r0, =0x02FF000A
    mcr p15, 0, r0, c9, c1, 0
    mov r0, #0x20
    mcr p15, 0, r0, c9, c1, 1

    ldr r0, ={all}
    mcr p15, 0, r0, c6, c0, 0
    ldr r0, ={main}
    mcr p15, 0, r0, c6, c1, 0
    ldr r0, ={ewram}
    mcr p15, 0, r0, c6, c2, 0
    ldr r0, ={iwram}
    mcr p15, 0, r0, c6, c3, 0
    ldr r0, ={stack}
    mcr p15, 0, r0, c6, c4, 0
    ldr r0, ={oam}
    mcr p15, 0, r0, c6, c5, 0
    ldr r0, ={vram}
    mcr p15, 0, r0, c6, c6, 0
    ldr r0, ={palette}
    mcr p15, 0, r0, c6, c7, 0
    ldr r0, ={cached_data}
    mcr p15, 0, r0, c2, c0, 0
    ldr r0, ={cached_code}
    mcr p15, 0, r0, c2, c0, 1
    ldr r0, ={buffered}
    mcr p15, 0, r0, c3, c0, 0
    ldr r0, ={data}
    mcr p15, 0, r0, c5, c0, 2
    ldr r0, ={code}
    mcr p15, 0, r0, c5, c0, 3

    mov r0, #0
    mcr p15, 0, r0, c7, c5, 0
    mcr p15, 0, r0, c7, c6, 0
    mcr p15, 0, r0, c7, c10, 4

    @ Protection, both caches, both fast memories, the vectors at zero, and jumps that do not
    @ change the kind of instructions, as on the ARM7.
    ldr r0, =0x0005907D
    mcr p15, 0, r0, c1, c0, 0

    ldr r0, =__itcm_start
    ldr r1, =__itcm_end
    ldr r2, =__itcm_from
1:  cmp r0, r1
    ldrlo r3, [r2], #4
    strlo r3, [r0], #4
    blo 1b

    mov r2, #0
    ldr r0, =__dtcm_start
    ldr r1, =__irq_stack
2:  cmp r0, r1
    strlo r2, [r0], #4
    blo 2b
    ldr r0, =__bss_start
    ldr r1, =__bss_end
3:  cmp r0, r1
    strlo r2, [r0], #4
    blo 3b

    @ One of them runs at a time, except for interrupts, which have a stack of their own.
    msr cpsr_c, #0xD2
    ldr sp, =__irq_stack
    msr cpsr_c, #0xD7
    ldr sp, =__stack
    msr cpsr_c, #0xDB
    ldr sp, =__stack
    msr cpsr_c, #0xD3
    ldr sp, =__stack
    ldr r0, =start
    bx r0
    .ltorg

    .section .vectors, "ax"
    .arm
    ldr pc, 1f
    ldr pc, 2f
    ldr pc, 3f
    ldr pc, 4f
    ldr pc, 5f
    ldr pc, 1f
    ldr pc, 6f
    ldr pc, 1f
1:  .word _start
2:  .word undefined_entry
3:  .word call_entry
4:  .word fetch_entry
5:  .word data_entry
6:  .word interrupt_entry

    .section .itcm.entry, "ax"
    .arm
    @ Keeps the registers of the game, with `back` as the distance to the instruction.
    .macro keep back
    str lr, [sp, #-4]!
    ldr lr, =GAME
    stmia lr, {{r0-r14}}^
    nop
    ldr r1, [sp], #4
    mrs r2, spsr
    .if \back
    sub r1, r1, #\back
    .endif
    str r1, [lr, #60]
    str r2, [lr, #64]
    mov r0, lr
    .endm

    .global resume
resume:
    ldr lr, =GAME
    ldr r1, [lr, #64]
    msr spsr_cxsf, r1
    ldmia lr, {{r0-r14}}^
    nop
    ldr lr, [lr, #60]
    movs pc, lr

data_entry:
    keep 8
    @ A bit tells whether it reads: most do, and there is a faster way for them.
    ldr lr, =resume
    tst r2, #0x20
    bne 1f
    ldr r1, [r1]
    tst r1, #0x100000
    bne on_arm_load
    b on_data
1:  ldrh r1, [r1]
    tst r1, #0x800
    bne on_thumb_load
    b on_data

fetch_entry:
    keep 4
    bl on_fetch
    b resume

call_entry:
    keep 0
    bl on_call
    b resume

undefined_entry:
    keep 0
    bl on_undefined
    b resume

interrupt_entry:
    stmdb sp!, {{r0-r3, r12, lr}}
    mrs r0, spsr
    tst r0, #15
    bne 1f
    @ The game was running.
    ldr r1, =GAME
    add r2, r1, #16
    stmia r2, {{r4-r14}}^
    nop
    ldmia sp!, {{r2, r3}}
    stmia r1!, {{r2, r3}}
    ldmia sp!, {{r2, r3, r12, lr}}
    stmia r1!, {{r2, r3}}
    str r12, [r1, #32]
    sub lr, lr, #4
    str lr, [r1, #44]
    str r0, [r1, #48]
    sub r0, r1, #16
    bl on_interrupt
    b resume
1:  @ This program was waiting for something.
    bl on_nested_interrupt
    ldmia sp!, {{r0-r3, r12, lr}}
    subs pc, lr, #4
    .ltorg
"#,
    all = const regions::ALL,
    main = const regions::MAIN,
    ewram = const regions::EWRAM,
    iwram = const regions::IWRAM,
    stack = const regions::STACK,
    oam = const regions::OAM,
    vram = const regions::VRAM,
    palette = const PALETTE,
    cached_data = const regions::CACHED_DATA,
    cached_code = const regions::CACHED_CODE,
    buffered = const regions::BUFFERED,
    data = const regions::DATA,
    code = const regions::CODE,
);
