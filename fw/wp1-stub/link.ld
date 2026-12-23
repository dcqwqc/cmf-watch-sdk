/* End of stock D395 11.0.0.57 app.bin (0x19B880 bytes); remaining fw0_sys tail is 0x4780 bytes */
ENTRY(wp1_view_proc)
MEMORY { FLASH (rx) : ORIGIN = 0x1019B880, LENGTH = 0x4780 }

SECTIONS
{
  .header : { KEEP(*(.header)) } > FLASH
  .text : { *(.text .text.*) } > FLASH
  .rodata : { *(.rodata .rodata.*) } > FLASH
  .data : { *(.data .data.*) } > FLASH
  .bss : { *(.bss .bss.* COMMON) } > FLASH
  /DISCARD/ : { *(.ARM.exidx .ARM.exidx.* .ARM.extab .ARM.extab.*) }
}

ASSERT(ADDR(.header) == 0x1019B880, "wp1-stub header must start at 0x1019B880");
ASSERT(SIZEOF(.data) + SIZEOF(.bss) == 0, "wp1-stub must not have writable statics");
