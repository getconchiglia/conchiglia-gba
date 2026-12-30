/* The hypervisor is a plain copy of memory. The loader puts it where it runs. */
OUTPUT_ARCH(arm)
ENTRY(_start)

MEMORY {
    main : ORIGIN = 0x02F40000, LENGTH = 0x38000
    itcm : ORIGIN = 0x01FF8000, LENGTH = 32K
    dtcm : ORIGIN = 0x02FF0000, LENGTH = 16K
}

SECTIONS {
    .main : {
        KEEP(*(.start))
        *(.text .text.*)
        *(.rodata .rodata.*)
        *(.data .data.*)
        . = ALIGN(32);
    } >main

    .itcm : {
        __itcm_start = .;
        KEEP(*(.vectors))
        *(.itcm .itcm.*)
        . = ALIGN(4);
        __itcm_end = .;
    } >itcm AT>main
    __itcm_from = LOADADDR(.itcm);

    /* Nothing here is copied: it is cleared, and the program fills it in. */
    .dtcm (NOLOAD) : {
        __dtcm_start = .;
        *(.dtcm .dtcm.*)
        . = ALIGN(4);
        __dtcm_end = .;
    } >dtcm
    /* The stacks grow down from the end towards the data. */
    __irq_stack = ORIGIN(dtcm) + LENGTH(dtcm) - 0x40;
    __stack = __irq_stack - 0xC00;
    ASSERT(__stack - __dtcm_end >= 0x1800, "There is too little room for the stack")

    .bss (__itcm_from + SIZEOF(.itcm)) (NOLOAD) : {
        . = ALIGN(32);
        __bss_start = .;
        *(.bss .bss.*)
        *(COMMON)
        . = ALIGN(32);
        __bss_end = .;
    } >main

    /DISCARD/ : { *(.ARM.*) *(.comment) *(.note*) }
}
