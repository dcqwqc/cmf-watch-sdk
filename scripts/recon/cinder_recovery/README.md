# WP2 recovery experiment

`guest.c` is the ARM guest used for the 73 MiB Cinder storage experiment. It is
source only. It has no device installation path. Its MMIO registers are supplied
by a locally modified QEMU build and do not exist on a watch.

The test stages a compacted FAT16 volume in free logical blocks before touching
the original. A validated map tells the guest where each staged 4 KiB block
belongs in the original 10 MiB `udisk` range. Each block is checked before and
after copying. A separate NOR plan lists replacement sectors. The guest compares
each sector byte for byte so an interrupted erase or program can resume. After
verification it jumps to the stock app.

The host prepares both maps and checks all source files. The guest has no general
filesystem parser or NAND driver. In QEMU, the volume MMIO is a logical file and
the NOR MMIO writes to a test file. This is a recovery protocol prototype, not a
deployable bootloader. `guest.c` requires `table.inc` and build-time expected
checksums supplied by the local test generator. No personal or vendor bytes are
included here.

The run logs and synthetic fixtures remain local because the old test harness
imports code from the AGPL `cmf-watch-utils` project and uses a pinned vendor
package. Reproduce the protocol in a standalone harness before considering a
release. See [Cinder storage](../../../docs/cinder-storage.md) for evidence and
open release gates.
