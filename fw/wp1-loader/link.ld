MEMORY { LOADER (rwx) : ORIGIN = 0, LENGTH = 0x20000 }

ENTRY(loader_main)

SECTIONS
{
  .entry : { KEEP(*(.entry)) } > LOADER
  .api : ALIGN(4) { KEEP(*(.api)) } > LOADER
  .text : { *(.text .text.*) } > LOADER
  .rodata : { *(.rodata .rodata.*) } > LOADER
  .data : { *(.data .data.*) *(.bss .bss.* COMMON) } > LOADER
  /DISCARD/ : { *(.ARM.exidx .ARM.exidx.* .ARM.extab .ARM.extab.*) }
}

ASSERT(ADDR(.entry) == 0 && SIZEOF(.entry) > 0, "loader_main must come first");
ASSERT(SIZEOF(.api) > 0, "WP1 API table must be retained in .api");
