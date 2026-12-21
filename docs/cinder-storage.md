# Cinder storage on Watch Pro 2

Cinder replaces the Exercise videos with a 64-byte empty SDFS image. The stock partition table still gives
`res_e` 64 MiB and `udisk` 10 MiB. A smaller OTA reduces transfer size. The FAT filesystem can only use
space inside its partition, and replacing the SDFS header does not prove that every old byte was erased.

## Compare packages offline

Run from the SDK root with the locked dependencies installed. Use a locally built Cinder OTA and the original
JX402 1.0.0.73 package. No watch connection is involved.

```sh
uv run --locked python scripts/recon/cinder_storage.py target/cinder/fw-wp2.bin
uv run --locked python scripts/recon/cinder_storage.py stock.bin --layout keep-b
```

The script measures decoded payloads against **hypothetical** layouts, including parts the updater may skip.
It returns 1 for any size conflict in the selected layouts. It cannot identify a watch's actual layout, verify
nested recovery behavior or authorize an update. It produces no flashable files.

| Layout | res_b | res_e | Runtime log start | udisk start | udisk capacity |
| --- | ---: | ---: | --- | --- | ---: |
| stock | 8 MiB | 64 MiB | 0x06480000 | 0x06680000 | 10 MiB |
| keep-b | 8 MiB | 1 MiB | 0x02580000 | 0x02780000 | 83.5 MiB |
| small-b | 128 KiB | 1 MiB | 0x01da0000 | 0x01fa0000 | 91.375 MiB |

Both trials move the 2 MiB runtime log and include the 10.5 MiB tail up to the 123 MiB logical NAND boundary.
They leave fonts and the 5 MiB physical/logical difference alone. The figures describe partition sizes before
filesystem overhead. With keep-b the formatted volume reported 171,008 sectors of 512 bytes and 4 KiB clusters.
The tail's ownership in every stock mode and future use of res_b remain open questions.

## QEMU observations

WP2 1.0.0.73, SDK e9c7629, Rust 1.98.0. The Cinder stub built to 32,501 bytes with the package size override.
Rust 1.100.1 still exceeded the 32 KiB linker region by 189 bytes. That limit is in NOR and independent of NAND.

- Used disposable virtual NOR/NAND pairs with matching partition table copies, the built Cinder app and its empty
  res_e. Staged through the emulated NAND driver. All three layouts mounted FAT, passed B and E resource checks
  and reached the launcher twice across a QMP reset. This tests prepared images. A normal OTA does not perform
  the layout migration.
- On keep-b, seeded two 4 KiB files at clusters 20 and 21,313 (last cluster). Checked their directory entries
  and payloads through guest reads. Settings reset reported `MSG_REBOOT, recover:1`, remounted the expanded
  volume and retained both files. Invalidating the boot sector on a separate copy triggered a fresh filesystem.
  Both entries disappeared while their payload bytes remained readable. Formatting is not secure erasure.
- A virtual multipart stock transfer with the external GPS trailer omitted wrote TEMP.bin (1,317,084 bytes)
  before rejecting res_e (58,777,088 decoded bytes against 1,048,576). The transfer ended unconfirmed.
  The launcher returned and the two payloads remained in the captured NAND. A separate untouched vendor OTA
  on the earlier 87e44a8 build hit the same size check after writing TEMP.bin. Neither run completed a stock restore.

## Migration and rollback requirements

1. Before sending any part, identify the exact current layout, check every decoded destination and verify a
   recoverable backup outside the watch. Block unknown layouts and ordinary stock rollback on expanded devices.
2. Use a dedicated offline migration step with the filesystem unmounted and logging stopped. The source and
   destination overlap. Copy files into a fresh volume, verify paths and hashes, and handle the moved runtime log.
   A cleanup app running after the OTA is too late.
3. A recovery environment must be able to resume after power loss at each write and reconcile both table copies.
   Verify the selected layout, mounted FAT geometry and files after reboot before retiring the backup.
4. For rollback, check that files fit a freshly formatted stock filesystem including cluster overhead.
   Restore stock geometry and the full resource contents together before booting stock. Refuse rollback on overflow.

These are design requirements. Power interruption, hardware migration, third-party installers and complete
rollback on a physical watch remain unverified. Keep both expanded layouts in the emulator.
