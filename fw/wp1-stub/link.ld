/* Unused 0xFF alignment cave between Cortex-M4 vector table (0x10000200..0x10000340)
 * and 4 KiB-aligned section at 0x10001000 inside stock D395 11.0.0.57 app.bin (0xCC0 = 3264 B).
 * Keeping the stub inside this cave keeps app.bin at exact stock size (0x19B880) and
 * TEMP.bin at exact stock size (0x1A4200) so physical D395 fw0_temp accepts the AOTA. */
ENTRY(wp1_view_proc)
MEMORY { FLASH (rx) : ORIGIN = 0x10000340, LENGTH = 0x0CC0 }

SECTIONS
{
  .header : { KEEP(*(.header)) } > FLASH
  .text : { *(.text .text.*) } > FLASH
  .rodata : { *(.rodata .rodata.*) } > FLASH
  .data : { *(.data .data.*) } > FLASH
  .bss : { *(.bss .bss.* COMMON) } > FLASH
  /DISCARD/ : { *(.ARM.exidx .ARM.exidx.* .ARM.extab .ARM.extab.*) }
}

ASSERT(ADDR(.header) == 0x10000340, "wp1-stub header must start at 0x10000340");
ASSERT(SIZEOF(.data) + SIZEOF(.bss) == 0, "wp1-stub must not have writable statics");
