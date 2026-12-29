MEMORY { CORE (rwx) : ORIGIN = 0x187FF000, LENGTH = 0xE00 }

ENTRY(core_main)

SECTIONS
{
  .entry : { KEEP(*(.entry)) } > CORE
  .text : { *(.text .text.*) } > CORE
  .rodata : { *(.rodata .rodata.*) } > CORE
  .data : { *(.data .data.*) *(.bss .bss.* COMMON) } > CORE
  /DISCARD/ : { *(.ARM.exidx .ARM.exidx.* .ARM.extab .ARM.extab.*) }
}

ASSERT(ADDR(.entry) == 0x187FF000 && SIZEOF(.entry) > 0, "core_main must start at 0x187FF000");
