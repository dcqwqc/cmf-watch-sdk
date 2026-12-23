/* Standalone zero-OEM ATS3085C ACTH image linked directly at XIP 0x10000000 (fw0_sys max 0x1A0000). */
ENTRY(reset_handler)

MEMORY
{
  FLASH (rx) : ORIGIN = 0x10000000, LENGTH = 0x1A0000
  SRAM (rwx) : ORIGIN = 0x01000000, LENGTH = 0x040000
}

SECTIONS
{
  .acth_header 0x10000000 :
  {
    KEEP(*(.acth_header))
  } > FLASH

  .vector_table 0x10000200 :
  {
    KEEP(*(.vector_table))
  } > FLASH

  .text : ALIGN(4)
  {
    *(.text .text.*)
  } > FLASH

  .rodata : ALIGN(4)
  {
    *(.rodata .rodata.*)
    . = ALIGN(4);
  } > FLASH

  .data : ALIGN(4)
  {
    *(.data .data.*)
  } > SRAM AT > FLASH

  .bss (NOLOAD) : ALIGN(4)
  {
    *(.bss .bss.* COMMON)
  } > SRAM

  /DISCARD/ : { *(.ARM.exidx .ARM.exidx.* .ARM.extab .ARM.extab.*) }
}

ASSERT(ADDR(.acth_header) == 0x10000000, "ACTH header must start at 0x10000000");
ASSERT(ADDR(.vector_table) == 0x10000200, "Cortex-M4 vector table must start at 0x10000200");
ASSERT(SIZEOF(.data) + SIZEOF(.bss) == 0, "blank-os stage-6 proof stays ROM/stack-only");
