/* A cartridge of the GBA. */
OUTPUT_ARCH(arm)
ENTRY(_start)

MEMORY {
    rom   : ORIGIN = 0x08000000, LENGTH = 32M
    iwram : ORIGIN = 0x03000000, LENGTH = 0x7000
    ewram : ORIGIN = 0x02000000, LENGTH = 256K
}

SECTIONS {
    .text : {
        KEEP(*(.header))
        *(.text .text.*)
        *(.cartridge .cartridge.*)
        . = ALIGN(4);
    } >rom

    /* Not in the cartridge, since melonDS loses the address when an instruction reads into the
       register that holds it, and the hypervisor would have to help with each. */
    .rodata : {
        __big_start = .;
        *(.rodata .rodata.*)
        . = ALIGN(4);
        __big_end = .;
    } >ewram AT>rom
    __big_from = LOADADDR(.rodata);

    .fast : {
        __fast_start = .;
        *(.fast .fast.*)
        *(.data .data.*)
        . = ALIGN(4);
        __fast_end = .;
    } >iwram AT>rom
    __fast_from = LOADADDR(.fast);

    .bss (NOLOAD) : {
        __bss_start = .;
        *(.bss .bss.*)
        . = ALIGN(4);
        __bss_end = .;
    } >iwram

    .big (NOLOAD) : { *(.big .big.*) } >ewram

    /DISCARD/ : { *(.ARM.*) *(.comment) *(.note*) }
}
