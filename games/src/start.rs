//! What a cartridge begins with, and the function for interruptions, in the way of most games:
//! it lives in the small memory, goes into the system mode, and calls a function in the
//! cartridge.

use core::arch::global_asm;

global_asm!(
    r#"
    .section .header, "ax"
    .arm
    .balign 4
    .global _start
_start:
    b 1f
    .space 156
    .ascii "CONCHIGLIA\0\0"
    .ascii "ZZZZ"
    .ascii "00"
    .byte 0x96, 0, 0
    .space 11
1:  mov r0, #0x12
    msr cpsr_c, r0
    ldr sp, =0x03007FA0
    mov r0, #0x1F
    msr cpsr_c, r0
    ldr sp, =0x03007F00

    ldr r4, =0x040000D4
    ldr r0, =__fast_from
    ldr r1, =__fast_start
    ldr r2, =__fast_end
    bl copy
    ldr r0, =__big_from
    ldr r1, =__big_start
    ldr r2, =__big_end
    bl copy
    ldr r0, =__bss_start
    ldr r1, =__bss_end
    mov r2, #0
3:  cmp r0, r1
    strlo r2, [r0], #4
    blo 3b

    ldr r0, =on_interruption
    ldr r1, =0x03007FFC
    str r0, [r1]
    ldr r0, =main
    mov lr, pc
    bx r0

copy:
    subs r2, r2, r1
    bxeq lr
    mov r2, r2, lsr #2
    orr r2, r2, #0x84000000
    str r0, [r4]
    str r1, [r4, #4]
    str r2, [r4, #8]
    bx lr
    .ltorg

    .section .fast.interruption, "ax"
    .arm
    .balign 4
on_interruption:
    mov r3, #0x04000000
    add r3, r3, #0x200
    ldr r2, [r3]
    and r0, r2, r2, lsr #16
    strh r0, [r3, #2]
    ldr r1, =0x03007FF8
    ldrh r2, [r1]
    orr r2, r2, r0
    strh r2, [r1]
    mrs r3, spsr
    stmfd sp!, {{r3, lr}}
    mrs r3, cpsr
    bic r3, r3, #0xDF
    orr r3, r3, #0x1F
    @ What comes at every line must not interrupt itself, however slow everything is.
    tst r0, #2
    orrne r3, r3, #0x80
    msr cpsr_cf, r3
    stmfd sp!, {{lr}}
    ldr r2, =interruption
    mov lr, pc
    bx r2
    ldmfd sp!, {{lr}}
    mrs r3, cpsr
    bic r3, r3, #0xDF
    orr r3, r3, #0x92
    msr cpsr_cf, r3
    ldmfd sp!, {{r3, lr}}
    msr spsr_cf, r3
    bx lr
    .ltorg
"#
);
